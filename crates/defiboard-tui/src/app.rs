//! App state machine + event loop.

use crate::data::{self, ActivityView, PoolDetail, PortfolioView, PositionsView};
use crate::event::AppEvent;
use crate::ui;
use anyhow::Result;
use crossterm::event::{Event, EventStream, KeyCode, KeyEventKind, KeyModifiers};
use defiboard_core::config::Config;
use defiboard_core::rpc::DefiboardRpc;
use defiboard_prices::PriceSource;
use futures::StreamExt;
use ratatui::backend::CrosstermBackend;
use ratatui::Terminal;
use solana_sdk::pubkey::Pubkey;
use std::io::Stdout;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};

pub type Tui = Terminal<CrosstermBackend<Stdout>>;

const TICK_INTERVAL: Duration = Duration::from_millis(500);
const PORTFOLIO_INTERVAL: Duration = Duration::from_secs(10);
const POSITIONS_INTERVAL: Duration = Duration::from_secs(15);
const ACTIVITY_INTERVAL: Duration = Duration::from_secs(20);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Portfolio,
    Pools,
    Positions,
    Activity,
}

impl Tab {
    pub const ALL: [Tab; 4] = [Tab::Portfolio, Tab::Pools, Tab::Positions, Tab::Activity];

    pub fn title(self) -> &'static str {
        match self {
            Tab::Portfolio => "Portfolio",
            Tab::Pools => "Pools",
            Tab::Positions => "Positions",
            Tab::Activity => "Activity",
        }
    }

    pub fn index(self) -> usize {
        Tab::ALL.iter().position(|t| *t == self).unwrap_or(0)
    }
}

pub enum LoadState<T> {
    Idle,
    Loading,
    Ready { data: T, fetched_at: Instant },
    Error(String),
}

impl<T> LoadState<T> {
    pub fn label(&self) -> &'static str {
        match self {
            LoadState::Idle => "—",
            LoadState::Loading => "loading…",
            LoadState::Ready { .. } => "ready",
            LoadState::Error(_) => "error",
        }
    }
}

pub struct App {
    pub wallet: Option<Pubkey>,
    pub rpc: Arc<DefiboardRpc>,
    pub prices: Arc<PriceSource>,
    pub rpc_url: String,

    pub current_tab: Tab,
    pub portfolio: LoadState<PortfolioView>,
    pub positions: LoadState<PositionsView>,
    pub activity: LoadState<ActivityView>,
    pub pool_detail: LoadState<PoolDetail>,

    pub pool_input: String,
    pub portfolio_cursor: usize,
    pub positions_cursor: usize,

    pub status: String,
    pub should_quit: bool,
    pub started_at: Instant,
}

impl App {
    pub fn new(cfg: Config, wallet: Option<Pubkey>) -> Self {
        let rpc = Arc::new(DefiboardRpc::new(cfg.rpc.http_url.clone()));
        let prices = Arc::new(PriceSource::new());
        let status = match wallet {
            Some(w) => format!("watching {}", w),
            None => "no --wallet supplied (Portfolio/Positions/Activity disabled)".to_string(),
        };
        Self {
            wallet,
            rpc,
            prices,
            rpc_url: cfg.rpc.http_url,
            current_tab: Tab::Portfolio,
            portfolio: LoadState::Idle,
            positions: LoadState::Idle,
            activity: LoadState::Idle,
            pool_detail: LoadState::Idle,
            pool_input: String::new(),
            portfolio_cursor: 0,
            positions_cursor: 0,
            status,
            should_quit: false,
            started_at: Instant::now(),
        }
    }

    pub async fn run(&mut self, term: &mut Tui) -> Result<()> {
        let (tx, mut rx) = unbounded_channel::<AppEvent>();

        // Background fetchers — only spawn if we have a wallet.
        if let Some(owner) = self.wallet {
            self.portfolio = LoadState::Loading;
            self.positions = LoadState::Loading;
            self.activity = LoadState::Loading;
            data::spawn_portfolio(
                self.rpc.clone(),
                self.prices.clone(),
                owner,
                tx.clone(),
                PORTFOLIO_INTERVAL,
            );
            data::spawn_positions(
                self.rpc.clone(),
                self.prices.clone(),
                owner,
                tx.clone(),
                POSITIONS_INTERVAL,
            );
            data::spawn_activity(self.rpc.clone(), owner, tx.clone(), ACTIVITY_INTERVAL);
        }

        // Tick loop for time-based UI updates.
        spawn_tick(tx.clone(), TICK_INTERVAL);

        // Crossterm input stream → AppEvent::Key.
        let key_tx = tx.clone();
        tokio::spawn(async move {
            let mut events = EventStream::new();
            while let Some(Ok(ev)) = events.next().await {
                if let Event::Key(k) = ev {
                    if key_tx.send(AppEvent::Key(k)).is_err() {
                        break;
                    }
                }
            }
        });

        loop {
            term.draw(|f| ui::render(f, self))?;
            if self.should_quit {
                break;
            }

            match rx.recv().await {
                Some(ev) => self.handle(ev, &tx),
                None => break,
            }
        }
        Ok(())
    }

    fn handle(&mut self, ev: AppEvent, tx: &UnboundedSender<AppEvent>) {
        match ev {
            AppEvent::Tick => {}
            AppEvent::Key(k) => {
                if k.kind != KeyEventKind::Press {
                    return;
                }
                if k.modifiers.contains(KeyModifiers::CONTROL) && k.code == KeyCode::Char('c') {
                    self.should_quit = true;
                    return;
                }
                self.handle_key(k.code, tx);
            }
            AppEvent::PortfolioReady(Ok(v)) => {
                self.portfolio = LoadState::Ready {
                    data: v,
                    fetched_at: Instant::now(),
                };
            }
            AppEvent::PortfolioReady(Err(e)) => {
                self.portfolio = LoadState::Error(format!("{e:#}"));
            }
            AppEvent::PositionsReady(Ok(v)) => {
                self.positions = LoadState::Ready {
                    data: v,
                    fetched_at: Instant::now(),
                };
            }
            AppEvent::PositionsReady(Err(e)) => {
                self.positions = LoadState::Error(format!("{e:#}"));
            }
            AppEvent::ActivityReady(Ok(v)) => {
                self.activity = LoadState::Ready {
                    data: v,
                    fetched_at: Instant::now(),
                };
            }
            AppEvent::ActivityReady(Err(e)) => {
                self.activity = LoadState::Error(format!("{e:#}"));
            }
            AppEvent::PoolReady(Ok(v)) => {
                self.pool_detail = LoadState::Ready {
                    data: v,
                    fetched_at: Instant::now(),
                };
            }
            AppEvent::PoolReady(Err(e)) => {
                self.pool_detail = LoadState::Error(format!("{e:#}"));
            }
        }
    }

    fn handle_key(&mut self, code: KeyCode, tx: &UnboundedSender<AppEvent>) {
        // Pools input mode captures keys only when the user is actively typing
        // into the input. An EMPTY input on the Pools tab still respects
        // global shortcuts like `q` / `tab` — otherwise the user is trapped on
        // that tab unable to quit. If they need to type an address that
        // *starts* with `q` (it shouldn't — Solana addrs are base58), they
        // can hit space first then backspace.
        if self.current_tab == Tab::Pools && self.pool_input_focused() {
            match code {
                KeyCode::Esc => self.pool_input.clear(),
                KeyCode::Enter => self.submit_pool_input(tx),
                KeyCode::Backspace => {
                    self.pool_input.pop();
                }
                KeyCode::Char(c) if c.is_ascii_graphic() => self.pool_input.push(c),
                KeyCode::Tab => self.next_tab(),
                KeyCode::BackTab => self.prev_tab(),
                _ => {}
            }
            return;
        }

        match code {
            KeyCode::Char('q') => self.should_quit = true,
            KeyCode::Tab => self.next_tab(),
            KeyCode::BackTab => self.prev_tab(),
            KeyCode::Char('1') => self.current_tab = Tab::Portfolio,
            KeyCode::Char('2') => self.current_tab = Tab::Pools,
            KeyCode::Char('3') => self.current_tab = Tab::Positions,
            KeyCode::Char('4') => self.current_tab = Tab::Activity,
            KeyCode::Down | KeyCode::Char('j') => self.cursor_down(),
            KeyCode::Up | KeyCode::Char('k') => self.cursor_up(),
            _ => {}
        }
    }

    /// Whether key input should be routed into the Pools tab's address-typing
    /// buffer. Was unconditionally true (causing `q` on Pools to be eaten);
    /// now only true when there's already text in the buffer.
    fn pool_input_focused(&self) -> bool {
        !self.pool_input.is_empty()
    }

    fn submit_pool_input(&mut self, tx: &UnboundedSender<AppEvent>) {
        let s = self.pool_input.trim().to_string();
        if s.is_empty() {
            return;
        }
        let addr = match s.parse::<Pubkey>() {
            Ok(p) => p,
            Err(e) => {
                self.pool_detail = LoadState::Error(format!("invalid pubkey: {e}"));
                return;
            }
        };
        self.pool_detail = LoadState::Loading;
        let rpc = self.rpc.clone();
        let prices = self.prices.clone();
        let tx = tx.clone();
        tokio::spawn(async move {
            let res = data::fetch_pool_detail(&rpc, &prices, &addr).await;
            let _ = tx.send(AppEvent::PoolReady(res));
        });
    }

    fn next_tab(&mut self) {
        let i = (self.current_tab.index() + 1) % Tab::ALL.len();
        self.current_tab = Tab::ALL[i];
    }

    fn prev_tab(&mut self) {
        let i = (self.current_tab.index() + Tab::ALL.len() - 1) % Tab::ALL.len();
        self.current_tab = Tab::ALL[i];
    }

    fn cursor_down(&mut self) {
        match self.current_tab {
            Tab::Portfolio => {
                if let LoadState::Ready { data, .. } = &self.portfolio {
                    if self.portfolio_cursor + 1 < data.rows.len() {
                        self.portfolio_cursor += 1;
                    }
                }
            }
            Tab::Positions => {
                if let LoadState::Ready { data, .. } = &self.positions {
                    if self.positions_cursor + 1 < data.rows.len() {
                        self.positions_cursor += 1;
                    }
                }
            }
            _ => {}
        }
    }

    fn cursor_up(&mut self) {
        match self.current_tab {
            Tab::Portfolio => {
                self.portfolio_cursor = self.portfolio_cursor.saturating_sub(1);
            }
            Tab::Positions => {
                self.positions_cursor = self.positions_cursor.saturating_sub(1);
            }
            _ => {}
        }
    }
}

fn spawn_tick(tx: UnboundedSender<AppEvent>, interval: Duration) {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(interval);
        loop {
            ticker.tick().await;
            if tx.send(AppEvent::Tick).is_err() {
                break;
            }
        }
    });
}

#[allow(dead_code)]
fn _ensure_used(_: UnboundedReceiver<AppEvent>) {}
