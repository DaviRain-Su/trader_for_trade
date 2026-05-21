//! Dashboard view: renders a wallet portfolio and refreshes on demand.
//!
//! The data layer (`crate::data`) is built on Tokio (solana-rpc-client +
//! reqwest), but gpui runs its own executor. We bridge the two by spawning the
//! fetch on a Tokio runtime `Handle` and shipping the result back through a
//! `oneshot` channel that the gpui task awaits — `oneshot::Receiver` is a plain
//! future, pollable on any executor.

use std::sync::Arc;

use crate::data::{self, PortfolioView};
use defiboard_core::rpc::DefiboardRpc;
use defiboard_prices::PriceSource;
use gpui::{
    div, prelude::*, px, rgb, Context, SharedString, Window,
};
use solana_sdk::pubkey::Pubkey;
use tokio::runtime::Handle;

const BG: u32 = 0x0d1117;
const PANEL: u32 = 0x161b22;
const BORDER: u32 = 0x30363d;
const TEXT: u32 = 0xc9d1d9;
const MUTED: u32 = 0x8b949e;
const ACCENT: u32 = 0x58a6ff;
const GREEN: u32 = 0x3fb950;

pub enum Load {
    Idle,
    Loading,
    Ready(PortfolioView),
    Error(String),
}

pub struct Dashboard {
    rpc: Arc<DefiboardRpc>,
    prices: Arc<PriceSource>,
    handle: Handle,
    wallet: Option<Pubkey>,
    rpc_url: SharedString,
    portfolio: Load,
}

impl Dashboard {
    pub fn new(
        handle: Handle,
        rpc_url: String,
        wallet: Option<Pubkey>,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut this = Self {
            rpc: Arc::new(DefiboardRpc::new(rpc_url.clone())),
            prices: Arc::new(PriceSource::new()),
            handle,
            wallet,
            rpc_url: rpc_url.into(),
            portfolio: Load::Idle,
        };
        if this.wallet.is_some() {
            this.refresh(cx);
        }
        this
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let Some(owner) = self.wallet else {
            return;
        };
        self.portfolio = Load::Loading;

        let (tx, rx) = futures::channel::oneshot::channel();
        let rpc = self.rpc.clone();
        let prices = self.prices.clone();
        self.handle.spawn(async move {
            let res = data::fetch_portfolio(&rpc, &prices, &owner).await;
            let _ = tx.send(res);
        });

        cx.spawn(async move |this, cx| {
            let Ok(res) = rx.await else {
                return;
            };
            this.update(cx, |this, cx| {
                this.portfolio = match res {
                    Ok(v) => Load::Ready(v),
                    Err(e) => Load::Error(format!("{e:#}")),
                };
                cx.notify();
            })
            .ok();
        })
        .detach();

        cx.notify();
    }

    fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let total = match &self.portfolio {
            Load::Ready(v) => format!("${:.2}", v.total_usd),
            _ => "—".to_string(),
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
                            .child(div().text_color(rgb(TEXT)).font_weight(gpui::FontWeight::BOLD).child("defiboard"))
                            .child(div().text_color(rgb(MUTED)).text_xs().child(self.rpc_url.clone())),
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
                            .on_click(cx.listener(|this, _ev, _window, cx| this.refresh(cx))),
                    ),
            )
    }

    fn render_body(&self) -> impl IntoElement {
        let content = match &self.portfolio {
            Load::Idle => div()
                .text_color(rgb(MUTED))
                .child("Pass --wallet <pubkey> to load a portfolio.")
                .into_any_element(),
            Load::Loading => div().text_color(rgb(MUTED)).child("loading…").into_any_element(),
            Load::Error(e) => div()
                .text_color(rgb(0xf85149))
                .child(format!("error: {e}"))
                .into_any_element(),
            Load::Ready(view) => self.render_table(view).into_any_element(),
        };

        div().flex().flex_col().flex_1().p_4().child(content)
    }

    fn render_table(&self, view: &PortfolioView) -> impl IntoElement {
        let header = div()
            .flex()
            .flex_row()
            .w_full()
            .px_2()
            .py_1()
            .text_xs()
            .text_color(rgb(MUTED))
            .border_b_1()
            .border_color(rgb(BORDER))
            .child(div().w(px(220.0)).child("ASSET"))
            .child(div().flex_1().text_right().child("AMOUNT"))
            .child(div().w(px(140.0)).text_right().child("PRICE"))
            .child(div().w(px(160.0)).text_right().child("VALUE"));

        let rows = view.rows.iter().enumerate().map(|(i, r)| {
            div()
                .flex()
                .flex_row()
                .w_full()
                .px_2()
                .py_1()
                .text_sm()
                .text_color(rgb(TEXT))
                .when(i % 2 == 1, |s| s.bg(rgb(PANEL)))
                .child(div().w(px(220.0)).child(SharedString::from(r.symbol_or_mint.clone())))
                .child(div().flex_1().text_right().child(format!("{:.6}", r.ui_amount)))
                .child(
                    div()
                        .w(px(140.0))
                        .text_right()
                        .text_color(rgb(MUTED))
                        .child(format!("${:.4}", r.usd_price)),
                )
                .child(div().w(px(160.0)).text_right().child(format!("${:.2}", r.usd_value)))
        });

        div()
            .flex()
            .flex_col()
            .w_full()
            .child(header)
            .child(
                div()
                    .id("rows")
                    .flex()
                    .flex_col()
                    .w_full()
                    .overflow_y_scroll()
                    .children(rows),
            )
    }
}

impl Render for Dashboard {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(rgb(BG))
            .text_color(rgb(TEXT))
            .font_family("Helvetica")
            .child(self.render_header(cx))
            .child(self.render_body())
    }
}
