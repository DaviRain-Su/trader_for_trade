//! Render tests using ratatui's TestBackend — no real terminal needed.

use ratatui::backend::TestBackend;
use ratatui::Terminal;

#[path = "../src/app.rs"]
mod app;
#[path = "../src/data.rs"]
mod data;
#[path = "../src/event.rs"]
mod event;
#[path = "../src/ui.rs"]
mod ui;

use app::{App, LoadState, Tab};
use data::{PortfolioRow, PortfolioView};
use defiboard_core::config::Config;
use std::time::Instant;

fn make_app() -> App {
    App::new(Config::fallback(), None)
}

fn rendered(width: u16, height: u16, app: &App) -> String {
    let backend = TestBackend::new(width, height);
    let mut term = Terminal::new(backend).unwrap();
    term.draw(|f| ui::render(f, app)).unwrap();
    let buf = term.backend().buffer().clone();
    let mut out = String::new();
    for y in 0..buf.area().height {
        for x in 0..buf.area().width {
            out.push_str(buf[(x, y)].symbol());
        }
        out.push('\n');
    }
    out
}

#[test]
fn renders_chrome_with_all_tabs() {
    let app = make_app();
    let s = rendered(120, 30, &app);
    assert!(s.contains("Portfolio"), "Portfolio tab present");
    assert!(s.contains("Pools"), "Pools tab present");
    assert!(s.contains("Positions"), "Positions tab present");
    assert!(s.contains("Activity"), "Activity tab present");
    assert!(
        s.contains("status:"),
        "status footer present"
    );
}

#[test]
fn portfolio_idle_when_no_wallet() {
    let app = make_app();
    let s = rendered(120, 30, &app);
    assert!(s.contains("--wallet"), "tells user to pass --wallet");
}

#[test]
fn portfolio_renders_sorted_rows() {
    let mut app = make_app();
    app.portfolio = LoadState::Ready {
        data: PortfolioView {
            owner: "Wallet111111111111111111111111111111111111111".to_string(),
            sol_ui: 100.0,
            total_usd: 12_345.67,
            rows: vec![
                PortfolioRow {
                    symbol_or_mint: "SOL".to_string(),
                    mint: "So11111111111111111111111111111111111111112".to_string(),
                    ui_amount: 100.0,
                    usd_price: 84.5,
                    usd_value: 8450.0,
                },
                PortfolioRow {
                    symbol_or_mint: "USDC".to_string(),
                    mint: "EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v".to_string(),
                    ui_amount: 3895.67,
                    usd_price: 1.0,
                    usd_value: 3895.67,
                },
            ],
        },
        fetched_at: Instant::now(),
    };
    let s = rendered(120, 30, &app);
    assert!(s.contains("SOL"), "SOL row");
    assert!(s.contains("USDC"), "USDC row");
    assert!(s.contains("$12345.67") || s.contains("12345.67"), "total shown");
    assert!(s.contains("84.5"), "SOL price shown");
}

#[test]
fn tab_switch_changes_visible_content() {
    let mut app = make_app();
    app.current_tab = Tab::Pools;
    let s = rendered(120, 30, &app);
    assert!(
        s.contains("Enter pool address"),
        "Pools tab shows input prompt; got:\n{s}"
    );
}
