//! Dashboard view: tabbed Solana wallet UI (Portfolio / Positions / Activity).
//!
//! The data layer (`crate::data`) is built on Tokio (solana-rpc-client +
//! reqwest), but gpui runs its own executor. We bridge the two by spawning the
//! fetch on a Tokio runtime `Handle` and shipping the result back through a
//! `oneshot` channel that the gpui task awaits — `oneshot::Receiver` is a plain
//! future, pollable on any executor (see `load_into`).

use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::data::{self, ActivityView, PoolDetail, PortfolioView, PositionsView};
use crate::field::TextField;
use defiboard_core::rpc::DefiboardRpc;
use defiboard_prices::PriceSource;
use defiboard_swap::Quote;
use defiboard_wallet::Wallet;
use gpui::{
    div, prelude::*, px, rgb, ClipboardItem, Context, MouseButton, PromptLevel, SharedString,
    Timer, Window,
};
use solana_sdk::pubkey::Pubkey;
use tokio::runtime::Handle;

/// How often loaded wallet tabs auto-refresh.
const AUTO_REFRESH: Duration = Duration::from_secs(20);

const BG: u32 = 0x0d1117;
const PANEL: u32 = 0x161b22;
const BORDER: u32 = 0x30363d;
const TEXT: u32 = 0xc9d1d9;
const MUTED: u32 = 0x8b949e;
const ACCENT: u32 = 0x58a6ff;
const GREEN: u32 = 0x3fb950;
const RED: u32 = 0xf85149;

pub enum Load<T> {
    Idle,
    Loading,
    Ready(T),
    Error(String),
}

/// State of a swap broadcast attempt (separate from the read-only quote).
enum SwapExec {
    Idle,
    Working(String),
    Done(data::SwapOutcome),
    Error(String),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Portfolio,
    Pools,
    Swap,
    Positions,
    Activity,
}

impl Tab {
    const ALL: [Tab; 5] = [
        Tab::Portfolio,
        Tab::Pools,
        Tab::Swap,
        Tab::Positions,
        Tab::Activity,
    ];

    fn title(self) -> &'static str {
        match self {
            Tab::Portfolio => "Portfolio",
            Tab::Pools => "Pools",
            Tab::Swap => "Swap",
            Tab::Positions => "Positions",
            Tab::Activity => "Activity",
        }
    }
}

/// Identifies a text input so generic key/focus handlers can route to it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum FieldId {
    Pool,
    SwapIn,
    SwapOut,
    SwapAmount,
    SwapSlippage,
}

pub struct Dashboard {
    rpc: Arc<DefiboardRpc>,
    prices: Arc<PriceSource>,
    handle: Handle,
    wallet: Option<Pubkey>,
    rpc_url: SharedString,
    current_tab: Tab,
    portfolio: Load<PortfolioView>,
    positions: Load<PositionsView>,
    activity: Load<ActivityView>,
    pool_field: TextField,
    pool: Load<PoolDetail>,
    swap_in: TextField,
    swap_out: TextField,
    swap_amount: TextField,
    swap_slippage: TextField,
    quote: Load<Quote>,
    signing_wallet: Option<Wallet>,
    swap_exec: SwapExec,
}

impl Dashboard {
    pub fn new(
        handle: Handle,
        rpc_url: String,
        wallet: Option<Pubkey>,
        signing_wallet: Option<Wallet>,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut this = Self {
            rpc: Arc::new(DefiboardRpc::new(rpc_url.clone())),
            prices: Arc::new(PriceSource::new()),
            handle,
            wallet,
            rpc_url: rpc_url.into(),
            current_tab: Tab::Portfolio,
            portfolio: Load::Idle,
            positions: Load::Idle,
            activity: Load::Idle,
            pool_field: TextField::new(cx.focus_handle(), "Raydium AMM/CLMM pool address"),
            pool: Load::Idle,
            swap_in: TextField::new(cx.focus_handle(), "input mint (e.g. So111…1112 for SOL)"),
            swap_out: TextField::new(cx.focus_handle(), "output mint"),
            swap_amount: TextField::new(cx.focus_handle(), "amount in atomic units"),
            swap_slippage: TextField::prefilled(cx.focus_handle(), "bps", "50"),
            quote: Load::Idle,
            signing_wallet,
            swap_exec: SwapExec::Idle,
        };
        if this.wallet.is_some() {
            this.load_tab(Tab::Portfolio, cx);
            this.start_auto_refresh(cx);
        }
        this
    }

    /// Periodically re-fetch any wallet tab that has already loaded once.
    fn start_auto_refresh(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| loop {
            Timer::after(AUTO_REFRESH).await;
            if this.update(cx, |this, cx| this.refresh_loaded(cx)).is_err() {
                break; // view dropped
            }
        })
        .detach();
    }

    fn refresh_loaded(&mut self, cx: &mut Context<Self>) {
        if self.wallet.is_none() {
            return;
        }
        // Skip Idle (never opened) and in-flight Loading tabs.
        if matches!(self.portfolio, Load::Ready(_) | Load::Error(_)) {
            self.load_tab(Tab::Portfolio, cx);
        }
        if matches!(self.positions, Load::Ready(_) | Load::Error(_)) {
            self.load_tab(Tab::Positions, cx);
        }
        if matches!(self.activity, Load::Ready(_) | Load::Error(_)) {
            self.load_tab(Tab::Activity, cx);
        }
    }

    /// Spawn `fut` on the Tokio runtime and feed its result back into `set`
    /// once it lands, re-rendering the view.
    fn load_into<T: Send + 'static>(
        &self,
        cx: &mut Context<Self>,
        fut: impl std::future::Future<Output = anyhow::Result<T>> + Send + 'static,
        set: impl Fn(&mut Self, Load<T>) + 'static,
    ) {
        let (tx, rx) = futures::channel::oneshot::channel();
        self.handle.spawn(async move {
            let _ = tx.send(fut.await);
        });
        cx.spawn(async move |this, cx| {
            let Ok(res) = rx.await else {
                return;
            };
            this.update(cx, |this, cx| {
                set(
                    this,
                    match res {
                        Ok(v) => Load::Ready(v),
                        Err(e) => Load::Error(format!("{e:#}")),
                    },
                );
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// (Re)fetch the data backing `tab`.
    fn load_tab(&mut self, tab: Tab, cx: &mut Context<Self>) {
        let Some(owner) = self.wallet else {
            return;
        };
        let rpc = self.rpc.clone();
        let prices = self.prices.clone();
        match tab {
            Tab::Portfolio => {
                self.portfolio = Load::Loading;
                self.load_into(
                    cx,
                    async move { data::fetch_portfolio(&rpc, &prices, &owner).await },
                    |this, s| this.portfolio = s,
                );
            }
            Tab::Positions => {
                self.positions = Load::Loading;
                self.load_into(
                    cx,
                    async move { data::fetch_positions(&rpc, &prices, &owner).await },
                    |this, s| this.positions = s,
                );
            }
            Tab::Activity => {
                self.activity = Load::Loading;
                self.load_into(
                    cx,
                    async move { data::fetch_activity(&rpc, &owner).await },
                    |this, s| this.activity = s,
                );
            }
            // Pools/Swap load on explicit submit, not on tab entry.
            Tab::Pools | Tab::Swap => {}
        }
    }

    fn is_tab_idle(&self, tab: Tab) -> bool {
        match tab {
            Tab::Portfolio => matches!(self.portfolio, Load::Idle),
            Tab::Positions => matches!(self.positions, Load::Idle),
            Tab::Activity => matches!(self.activity, Load::Idle),
            Tab::Pools | Tab::Swap => false,
        }
    }

    fn select_tab(&mut self, tab: Tab, window: &mut Window, cx: &mut Context<Self>) {
        self.current_tab = tab;
        match tab {
            Tab::Pools => window.focus(&self.pool_field.focus),
            Tab::Swap => window.focus(&self.swap_in.focus),
            _ if self.is_tab_idle(tab) => self.load_tab(tab, cx),
            _ => {}
        }
        cx.notify();
    }

    fn submit_pool(&mut self, cx: &mut Context<Self>) {
        let s = self.pool_field.content.trim().to_string();
        if s.is_empty() {
            return;
        }
        let addr = match s.parse::<Pubkey>() {
            Ok(p) => p,
            Err(e) => {
                self.pool = Load::Error(format!("invalid pubkey: {e}"));
                cx.notify();
                return;
            }
        };
        self.pool = Load::Loading;
        let rpc = self.rpc.clone();
        let prices = self.prices.clone();
        self.load_into(
            cx,
            async move { data::fetch_pool_detail(&rpc, &prices, &addr).await },
            |this, s| this.pool = s,
        );
    }

    fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        // TOTAL reflects the active tab's value (Activity has no $ total).
        let total = match self.current_tab {
            Tab::Portfolio => match &self.portfolio {
                Load::Ready(v) => format!("${:.2}", v.total_usd),
                _ => "—".to_string(),
            },
            Tab::Positions => match &self.positions {
                Load::Ready(v) => format!("${:.2}", v.total_usd),
                _ => "—".to_string(),
            },
            Tab::Activity | Tab::Pools | Tab::Swap => "—".to_string(),
        };
        let wallet = self
            .wallet
            .map(|w| data::short_addr(&w.to_string()))
            .unwrap_or_else(|| "no wallet".to_string());

        div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .w_full()
            .px_4()
            .py_3()
            .bg(rgb(PANEL))
            .border_b_1()
            .border_color(rgb(BORDER))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap_2()
                            .items_baseline()
                            .child(
                                div()
                                    .text_color(rgb(TEXT))
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .child("defiboard"),
                            )
                            .child(
                                div()
                                    .text_color(rgb(MUTED))
                                    .text_xs()
                                    .child(self.rpc_url.clone()),
                            ),
                    )
                    .child(div().text_color(rgb(ACCENT)).text_sm().child(wallet)),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_4()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .items_end()
                            .child(div().text_color(rgb(MUTED)).text_xs().child("TOTAL"))
                            .child(div().text_color(rgb(GREEN)).text_xl().child(total)),
                    )
                    .child(
                        div()
                            .id("refresh")
                            .px_3()
                            .py_1()
                            .bg(rgb(BG))
                            .border_1()
                            .border_color(rgb(BORDER))
                            .rounded_md()
                            .cursor_pointer()
                            .text_color(rgb(TEXT))
                            .hover(|s| s.border_color(rgb(ACCENT)))
                            .active(|s| s.opacity(0.7))
                            .child("Refresh")
                            .on_click(cx.listener(|this, _ev, _window, cx| {
                                this.load_tab(this.current_tab, cx)
                            })),
                    ),
            )
    }

    fn render_tabs(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let current = self.current_tab;
        div()
            .flex()
            .flex_row()
            .w_full()
            .gap_1()
            .px_4()
            .pt_3()
            .bg(rgb(PANEL))
            .children(Tab::ALL.map(|tab| {
                let selected = tab == current;
                div()
                    .id(SharedString::from(tab.title()))
                    .px_4()
                    .py_2()
                    .cursor_pointer()
                    .border_b_2()
                    .border_color(rgb(if selected { ACCENT } else { PANEL }))
                    .text_color(rgb(if selected { TEXT } else { MUTED }))
                    .hover(|s| s.text_color(rgb(TEXT)))
                    .child(tab.title())
                    .on_click(
                        cx.listener(move |this, _ev, window, cx| this.select_tab(tab, window, cx)),
                    )
            }))
    }

    fn render_body(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        const NEED_WALLET: &str = "Pass --wallet <pubkey> to load data.";
        let content = match self.current_tab {
            Tab::Portfolio => {
                self.render_load(&self.portfolio, NEED_WALLET, Self::render_portfolio)
            }
            Tab::Positions => {
                self.render_load(&self.positions, NEED_WALLET, Self::render_positions)
            }
            Tab::Activity => self.render_load(&self.activity, NEED_WALLET, Self::render_activity),
            Tab::Pools => self.render_pools(window, cx).into_any_element(),
            Tab::Swap => self.render_swap(window, cx).into_any_element(),
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .p_4()
            .child(content)
    }

    /// Map a `Load<T>` to an element, delegating the `Ready` case to `ready`.
    fn render_load<T>(
        &self,
        state: &Load<T>,
        idle: &str,
        ready: impl Fn(&T) -> gpui::AnyElement,
    ) -> gpui::AnyElement {
        match state {
            Load::Idle => div()
                .text_color(rgb(MUTED))
                .child(idle.to_string())
                .into_any_element(),
            Load::Loading => div()
                .text_color(rgb(MUTED))
                .child("loading…")
                .into_any_element(),
            Load::Error(e) => div()
                .text_color(rgb(RED))
                .child(format!("error: {e}"))
                .into_any_element(),
            Load::Ready(v) => ready(v),
        }
    }

    fn render_portfolio(view: &PortfolioView) -> gpui::AnyElement {
        let header = table_header([
            ("ASSET", 220.0, false),
            ("AMOUNT", 0.0, true),
            ("PRICE", 140.0, true),
            ("VALUE", 160.0, true),
        ]);

        let rows = view.rows.iter().enumerate().map(|(i, r)| {
            table_row(i)
                .child(
                    div()
                        .w(px(220.0))
                        .px_1()
                        .child(copyable(r.mint.clone(), r.symbol_or_mint.clone())),
                )
                .child(cell_grow(format!("{:.6}", r.ui_amount)))
                .child(cell_r_muted(140.0, format!("${:.4}", r.usd_price)))
                .child(cell_r(160.0, format!("${:.2}", r.usd_value)))
        });

        scroll_table(header, rows)
    }

    fn render_positions(view: &PositionsView) -> gpui::AnyElement {
        if view.rows.is_empty() {
            return div()
                .text_color(rgb(MUTED))
                .child("No Raydium AMM/CLMM positions found.")
                .into_any_element();
        }

        let header = table_header([
            ("TYPE", 70.0, false),
            ("PAIR", 200.0, false),
            ("RANGE", 0.0, false),
            ("AMOUNTS", 200.0, true),
            ("VALUE", 140.0, true),
        ]);

        let rows = view.rows.iter().enumerate().map(|(i, r)| {
            let range = match r.range {
                Some((lo, hi, in_range)) => {
                    format!("[{}, {}] {}", lo, hi, if in_range { "✓" } else { "✗" })
                }
                None => "—".to_string(),
            };
            let range_color = match r.range {
                Some((_, _, true)) => GREEN,
                Some((_, _, false)) => RED,
                None => MUTED,
            };
            table_row(i)
                .child(cell_l(70.0, r.kind.label().to_string()))
                .child(cell_l(200.0, r.pair.clone()))
                .child(
                    div()
                        .flex_1()
                        .px_1()
                        .text_color(rgb(range_color))
                        .child(range),
                )
                .child(cell_r(
                    200.0,
                    format!("{:.4} / {:.4}", r.amount_0_ui, r.amount_1_ui),
                ))
                .child(cell_r(140.0, format!("${:.2}", r.value_usd)))
        });

        scroll_table(header, rows)
    }

    fn render_activity(view: &ActivityView) -> gpui::AnyElement {
        if view.rows.is_empty() {
            return div()
                .text_color(rgb(MUTED))
                .child("No recent transactions.")
                .into_any_element();
        }

        let header = table_header([
            ("SIGNATURE", 200.0, false),
            ("SLOT", 120.0, false),
            ("AGE", 0.0, false),
            ("STATUS", 100.0, true),
        ]);

        let rows = view.rows.iter().enumerate().map(|(i, r)| {
            let (status, color) = if r.err { ("fail", RED) } else { ("ok", GREEN) };
            table_row(i)
                .child(div().w(px(200.0)).px_1().child(copyable(
                    r.signature.clone(),
                    data::short_addr(&r.signature),
                )))
                .child(cell_l(120.0, r.slot.to_string()))
                .child(
                    div()
                        .flex_1()
                        .px_1()
                        .text_color(rgb(MUTED))
                        .child(age(r.block_time)),
                )
                .child(
                    div()
                        .w(px(100.0))
                        .px_1()
                        .text_right()
                        .text_color(rgb(color))
                        .child(status),
                )
        });

        scroll_table(header, rows)
    }

    fn field(&self, id: FieldId) -> &TextField {
        match id {
            FieldId::Pool => &self.pool_field,
            FieldId::SwapIn => &self.swap_in,
            FieldId::SwapOut => &self.swap_out,
            FieldId::SwapAmount => &self.swap_amount,
            FieldId::SwapSlippage => &self.swap_slippage,
        }
    }

    fn field_mut(&mut self, id: FieldId) -> &mut TextField {
        match id {
            FieldId::Pool => &mut self.pool_field,
            FieldId::SwapIn => &mut self.swap_in,
            FieldId::SwapOut => &mut self.swap_out,
            FieldId::SwapAmount => &mut self.swap_amount,
            FieldId::SwapSlippage => &mut self.swap_slippage,
        }
    }

    fn on_field_submit(&mut self, id: FieldId, cx: &mut Context<Self>) {
        match id {
            FieldId::Pool => self.submit_pool(cx),
            FieldId::SwapIn | FieldId::SwapOut | FieldId::SwapAmount | FieldId::SwapSlippage => {
                self.submit_quote(cx)
            }
        }
    }

    /// A bordered, editable single-line input box for `id`.
    fn render_input(
        &self,
        id: FieldId,
        elem_id: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let tf = self.field(id);
        let focused = tf.focus.is_focused(window);
        let display = if tf.content.is_empty() {
            if focused {
                "│".to_string()
            } else {
                tf.placeholder.to_string()
            }
        } else {
            format!("{}{}", tf.content, if focused { "│" } else { "" })
        };
        let color = if tf.content.is_empty() && !focused {
            MUTED
        } else {
            TEXT
        };
        let focus = tf.focus.clone();

        div()
            .id(elem_id)
            .track_focus(&tf.focus)
            .flex_1()
            .px_2()
            .py_1()
            .bg(rgb(BG))
            .border_1()
            .border_color(rgb(if focused { ACCENT } else { BORDER }))
            .rounded_md()
            .text_sm()
            .text_color(rgb(color))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |_this, _ev, window, _cx| window.focus(&focus)),
            )
            .on_key_down(cx.listener(move |this, ev, _window, cx| {
                if this.field_mut(id).on_key(ev) {
                    this.on_field_submit(id, cx);
                }
                cx.notify();
            }))
            .child(display)
    }

    fn render_pools(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let field_row = div()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .w_full()
            .child(
                div()
                    .w(px(60.0))
                    .text_color(rgb(MUTED))
                    .text_sm()
                    .child("Pool"),
            )
            .child(self.render_input(FieldId::Pool, "pool-field", window, cx))
            .child(action_button(
                "pool-lookup",
                "Look up",
                cx.listener(|this, _ev, _w, cx| this.submit_pool(cx)),
            ));

        div()
            .flex()
            .flex_col()
            .w_full()
            .flex_1()
            .min_h_0()
            .gap_3()
            .child(field_row)
            .child(self.render_load(
                &self.pool,
                "Enter a pool address above.",
                Self::render_pool_detail,
            ))
    }

    fn render_swap(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let form = div()
            .flex()
            .flex_col()
            .w_full()
            .gap_2()
            .child(swap_row(
                "From",
                self.render_input(FieldId::SwapIn, "swap-in", window, cx),
            ))
            .child(swap_row(
                "To",
                self.render_input(FieldId::SwapOut, "swap-out", window, cx),
            ))
            .child(swap_row(
                "Amount",
                self.render_input(FieldId::SwapAmount, "swap-amount", window, cx),
            ))
            .child(swap_row(
                "Slippage",
                self.render_input(FieldId::SwapSlippage, "swap-slippage", window, cx),
            ))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_end()
                    .w_full()
                    .child(action_button(
                        "swap-quote",
                        "Get quote",
                        cx.listener(|this, _ev, _w, cx| this.submit_quote(cx)),
                    )),
            );

        div()
            .flex()
            .flex_col()
            .w_full()
            .flex_1()
            .min_h_0()
            .gap_3()
            .child(form)
            .child(
                div().text_color(rgb(MUTED)).text_xs().child(
                    "Jupiter quote. Amount is in atomic units; slippage in bps (50 = 0.5%).",
                ),
            )
            .child(self.render_load(&self.quote, "Fill the form and get a quote.", render_quote))
            .child(self.render_swap_exec(cx))
    }

    fn render_swap_exec(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let section = div()
            .flex()
            .flex_col()
            .w_full()
            .gap_2()
            .pt_2()
            .border_t_1()
            .border_color(rgb(BORDER));

        let Some(wallet) = self.signing_wallet.as_ref() else {
            return section.child(div().text_color(rgb(MUTED)).text_xs().child(
                "Swap execution disabled. Relaunch with --keypair <path> to sign and broadcast.",
            ));
        };

        let signer = data::short_addr(&wallet.pubkey().to_string());
        let can_exec = matches!(self.quote, Load::Ready(_));

        let button = if can_exec {
            div()
                .id("swap-exec")
                .px_3()
                .py_1()
                .bg(rgb(0x238636))
                .rounded_md()
                .cursor_pointer()
                .text_sm()
                .hover(|s| s.bg(rgb(0x2ea043)))
                .active(|s| s.opacity(0.7))
                .child("Execute swap")
                .on_click(cx.listener(|this, _ev, window, cx| this.execute_swap(window, cx)))
                .into_any_element()
        } else {
            div()
                .px_3()
                .py_1()
                .bg(rgb(PANEL))
                .rounded_md()
                .text_sm()
                .text_color(rgb(MUTED))
                .child("Get a quote first")
                .into_any_element()
        };

        let status = match &self.swap_exec {
            SwapExec::Idle => div().into_any_element(),
            SwapExec::Working(s) => div()
                .text_color(rgb(MUTED))
                .text_sm()
                .child(s.clone())
                .into_any_element(),
            SwapExec::Error(e) => div()
                .text_color(rgb(RED))
                .text_sm()
                .child(format!("error: {e}"))
                .into_any_element(),
            SwapExec::Done(outcome) => render_outcome(outcome),
        };

        section
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .w_full()
                    .child(
                        div()
                            .text_color(rgb(MUTED))
                            .text_xs()
                            .child(format!("signer {signer}")),
                    )
                    .child(button),
            )
            .child(status)
    }

    fn submit_quote(&mut self, cx: &mut Context<Self>) {
        let input = self.swap_in.content.trim().to_string();
        let output = self.swap_out.content.trim().to_string();
        let amount_s = self.swap_amount.content.trim().to_string();
        if input.is_empty() || output.is_empty() || amount_s.is_empty() {
            self.quote = Load::Error("fill in From, To, and Amount".to_string());
            cx.notify();
            return;
        }
        let amount: u64 = match amount_s.parse() {
            Ok(a) => a,
            Err(_) => {
                self.quote = Load::Error("amount must be an integer in atomic units".to_string());
                cx.notify();
                return;
            }
        };
        // Blank/invalid slippage falls back to 50 bps.
        let slippage_bps: u32 = self.swap_slippage.content.trim().parse().unwrap_or(50);
        self.quote = Load::Loading;
        self.load_into(
            cx,
            async move { defiboard_swap::fetch_quote(&input, &output, amount, slippage_bps).await },
            |this, s| this.quote = s,
        );
    }

    /// Broadcast the current quote. Gated behind a native confirmation prompt;
    /// only proceeds if the user explicitly approves.
    fn execute_swap(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Load::Ready(quote) = &self.quote else {
            return;
        };
        let Some(wallet) = self.signing_wallet.clone() else {
            self.swap_exec =
                SwapExec::Error("no signing wallet — relaunch with --keypair <path>".to_string());
            cx.notify();
            return;
        };
        let quote = quote.clone();
        let rpc = self.rpc.clone();
        let handle = self.handle.clone();

        let detail = format!(
            "Spends {} atomic units of {} for ~{} of {}. This sends a real transaction.",
            quote.in_amount,
            data::short_addr(&quote.input_mint),
            quote.out_amount,
            data::short_addr(&quote.output_mint),
        );
        let answer = window.prompt(
            PromptLevel::Warning,
            "Broadcast this swap?",
            Some(&detail),
            &["Broadcast", "Cancel"],
            cx,
        );
        self.swap_exec = SwapExec::Working("awaiting confirmation…".to_string());
        cx.notify();

        cx.spawn(async move |this, cx| {
            if !matches!(answer.await, Ok(0)) {
                this.update(cx, |this, cx| {
                    this.swap_exec = SwapExec::Idle;
                    cx.notify();
                })
                .ok();
                return;
            }
            this.update(cx, |this, cx| {
                this.swap_exec = SwapExec::Working("submitting…".to_string());
                cx.notify();
            })
            .ok();

            let (tx, rx) = futures::channel::oneshot::channel();
            handle.spawn(async move {
                let _ = tx.send(data::execute_swap(&rpc, &wallet, &quote).await);
            });
            let result = rx.await;

            this.update(cx, |this, cx| {
                this.swap_exec = match result {
                    Ok(Ok(outcome)) => SwapExec::Done(outcome),
                    Ok(Err(e)) => SwapExec::Error(format!("{e:#}")),
                    Err(_) => SwapExec::Error("execution task cancelled".to_string()),
                };
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn render_pool_detail(d: &PoolDetail) -> gpui::AnyElement {
        // (label, value, is_address) — address rows render as copyable spans.
        let rows: Vec<(&'static str, String, bool)> = match d {
            PoolDetail::Amm {
                pool,
                coin_mint,
                pc_mint,
                coin_ui,
                pc_ui,
                price,
                tvl_usd,
            } => vec![
                ("Type", "Raydium AMM v4".to_string(), false),
                ("Pool", pool.clone(), true),
                ("Coin mint", coin_mint.clone(), true),
                ("PC mint", pc_mint.clone(), true),
                ("Coin reserve", format!("{:.6}", coin_ui), false),
                ("PC reserve", format!("{:.6}", pc_ui), false),
                ("Price (pc/coin)", format!("{:.6}", price), false),
                ("TVL", format!("${:.2}", tvl_usd), false),
            ],
            PoolDetail::Clmm {
                pool,
                token_0,
                token_1,
                liquidity,
                tick_current,
                tick_spacing,
                price_ui,
            } => vec![
                ("Type", "Raydium CLMM".to_string(), false),
                ("Pool", pool.clone(), true),
                ("Token 0", token_0.clone(), true),
                ("Token 1", token_1.clone(), true),
                ("Liquidity", liquidity.to_string(), false),
                ("Tick current", tick_current.to_string(), false),
                ("Tick spacing", tick_spacing.to_string(), false),
                ("Price (t1/t0)", format!("{:.6}", price_ui), false),
            ],
        };

        div()
            .flex()
            .flex_col()
            .w_full()
            .children(rows.into_iter().map(|(k, v, is_addr)| {
                let value: gpui::AnyElement = if is_addr {
                    copyable(v.clone(), v).into_any_element()
                } else {
                    div().child(v).into_any_element()
                };
                div()
                    .flex()
                    .flex_row()
                    .w_full()
                    .py_1()
                    .border_b_1()
                    .border_color(rgb(BORDER))
                    .child(div().w(px(160.0)).text_color(rgb(MUTED)).text_sm().child(k))
                    .child(div().flex_1().text_sm().child(value))
            }))
            .into_any_element()
    }
}

impl Render for Dashboard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(rgb(BG))
            .text_color(rgb(TEXT))
            .font_family("Helvetica")
            .child(self.render_header(cx))
            .child(self.render_tabs(cx))
            .child(self.render_body(window, cx))
    }
}

// --------- table element helpers --------------------------------------------

/// A header cell: `(label, fixed_width_px, right_aligned)`. Width `0.0` means
/// flex-grow to fill remaining space.
fn table_header<const N: usize>(cols: [(&'static str, f32, bool); N]) -> gpui::Stateful<gpui::Div> {
    let mut row = div()
        .id("thead")
        .flex()
        .flex_row()
        .w_full()
        .px_2()
        .py_1()
        .text_xs()
        .text_color(rgb(MUTED))
        .border_b_1()
        .border_color(rgb(BORDER));
    for (label, width, right) in cols {
        let mut c = div().px_1();
        c = if width == 0.0 {
            c.flex_1()
        } else {
            c.w(px(width))
        };
        if right {
            c = c.text_right();
        }
        row = row.child(c.child(label));
    }
    row
}

fn table_row(i: usize) -> gpui::Div {
    div()
        .flex()
        .flex_row()
        .w_full()
        .px_2()
        .py_1()
        .text_sm()
        .text_color(rgb(TEXT))
        .when(i % 2 == 1, |s| s.bg(rgb(PANEL)))
}

fn scroll_table(
    header: gpui::Stateful<gpui::Div>,
    rows: impl IntoIterator<Item = gpui::Div>,
) -> gpui::AnyElement {
    div()
        .flex()
        .flex_col()
        .w_full()
        .flex_1()
        .min_h_0()
        .child(header)
        .child(
            div()
                .id("rows")
                .flex()
                .flex_col()
                .w_full()
                .flex_1()
                .overflow_y_scroll()
                .children(rows),
        )
        .into_any_element()
}

fn cell_l(width: f32, text: impl Into<SharedString>) -> gpui::Div {
    div().w(px(width)).px_1().child(text.into())
}

fn cell_r(width: f32, text: impl Into<SharedString>) -> gpui::Div {
    div().w(px(width)).px_1().text_right().child(text.into())
}

fn cell_r_muted(width: f32, text: impl Into<SharedString>) -> gpui::Div {
    div()
        .w(px(width))
        .px_1()
        .text_right()
        .text_color(rgb(MUTED))
        .child(text.into())
}

fn cell_grow(text: impl Into<SharedString>) -> gpui::Div {
    div().flex_1().px_1().text_right().child(text.into())
}

/// A clickable span that copies `value` to the clipboard when clicked, showing
/// `display`. Uses the `&mut App` handed to click listeners, so it needs no
/// view state.
fn copyable(value: String, display: impl Into<SharedString>) -> impl IntoElement {
    let to_copy = value.clone();
    div()
        .id(SharedString::from(value))
        .cursor_pointer()
        .hover(|s| s.text_color(rgb(ACCENT)))
        .child(display.into())
        .on_click(move |_ev, _window, app| {
            app.write_to_clipboard(ClipboardItem::new_string(to_copy.clone()));
        })
}

/// A `label : value` row with a bottom divider.
fn kv_row((k, v): (&'static str, String)) -> gpui::Div {
    div()
        .flex()
        .flex_row()
        .w_full()
        .py_1()
        .border_b_1()
        .border_color(rgb(BORDER))
        .child(div().w(px(160.0)).text_color(rgb(MUTED)).text_sm().child(k))
        .child(div().flex_1().text_sm().child(v))
}

/// A label + input pair on one row (used by the swap form).
fn swap_row(label: &'static str, input: impl IntoElement) -> impl IntoElement {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap_2()
        .w_full()
        .child(
            div()
                .w(px(60.0))
                .text_color(rgb(MUTED))
                .text_sm()
                .child(label),
        )
        .child(input)
}

fn action_button(
    id: &'static str,
    label: &'static str,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .px_3()
        .py_1()
        .bg(rgb(BG))
        .border_1()
        .border_color(rgb(BORDER))
        .rounded_md()
        .cursor_pointer()
        .text_sm()
        .hover(|s| s.border_color(rgb(ACCENT)))
        .active(|s| s.opacity(0.7))
        .child(label)
        .on_click(on_click)
}

fn render_quote(q: &Quote) -> gpui::AnyElement {
    let mut rows: Vec<(&'static str, String)> = vec![
        ("Mode", q.swap_mode.clone()),
        (
            "In",
            format!("{} ({})", q.in_amount, data::short_addr(&q.input_mint)),
        ),
        (
            "Out",
            format!("{} ({})", q.out_amount, data::short_addr(&q.output_mint)),
        ),
        (
            "Worst-case out",
            format!("{}  ({} bps)", q.other_amount_threshold, q.slippage_bps),
        ),
        ("Price impact", format!("{}%", q.price_impact_pct)),
    ];
    if let Some(usd) = &q.swap_usd_value {
        let short: String = usd.chars().take(12).collect();
        rows.push(("USD value", format!("~${short}")));
    }
    rows.push(("Route", format!("{} hop(s)", q.route_plan.len())));

    let steps = q.route_plan.iter().enumerate().map(|(i, step)| {
        let label = step
            .swap_info
            .label
            .clone()
            .unwrap_or_else(|| "?".to_string());
        let pct = step.percent.map(|p| format!("{p}%")).unwrap_or_default();
        div()
            .flex()
            .flex_row()
            .w_full()
            .py_1()
            .text_sm()
            .child(
                div()
                    .w(px(28.0))
                    .text_color(rgb(MUTED))
                    .child(format!("{}.", i + 1)),
            )
            .child(div().w(px(140.0)).child(label))
            .child(div().flex_1().text_color(rgb(MUTED)).child(format!(
                "{} → {}  {}",
                data::short_addr(&step.swap_info.input_mint),
                data::short_addr(&step.swap_info.output_mint),
                pct
            )))
    });

    div()
        .flex()
        .flex_col()
        .w_full()
        .gap_3()
        .child(
            div()
                .flex()
                .flex_col()
                .w_full()
                .children(rows.into_iter().map(kv_row)),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .w_full()
                .child(div().text_color(rgb(MUTED)).text_xs().pb_1().child("ROUTE"))
                .children(steps),
        )
        .into_any_element()
}

fn render_outcome(outcome: &data::SwapOutcome) -> gpui::AnyElement {
    use data::SwapOutcome;
    let (label, color, sig) = match outcome {
        SwapOutcome::Confirmed { signature, slot } => {
            (format!("CONFIRMED at slot {slot}"), GREEN, Some(signature))
        }
        SwapOutcome::Failed { signature, err } => (format!("FAILED: {err}"), RED, Some(signature)),
        SwapOutcome::Expired { signature } => (
            "EXPIRED (blockhash window passed)".to_string(),
            MUTED,
            Some(signature),
        ),
    };

    let mut col = div()
        .flex()
        .flex_col()
        .gap_1()
        .child(div().text_color(rgb(color)).text_sm().child(label));
    if let Some(sig) = sig {
        let url = format!("https://solscan.io/tx/{sig}");
        col = col.child(
            div()
                .text_color(rgb(ACCENT))
                .text_xs()
                .child(copyable(url.clone(), url)),
        );
    }
    col.into_any_element()
}

fn age(block_time: Option<i64>) -> String {
    let Some(bt) = block_time else {
        return "—".to_string();
    };
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let secs = (now - bt).max(0);
    if secs < 60 {
        format!("{secs}s ago")
    } else if secs < 3600 {
        format!("{}m ago", secs / 60)
    } else if secs < 86400 {
        format!("{}h ago", secs / 3600)
    } else {
        format!("{}d ago", secs / 86400)
    }
}
