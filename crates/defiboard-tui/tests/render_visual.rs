//! Visual snapshot — prints the rendered TUI to stdout when run with --nocapture.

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
use data::{
    ActivityRow, ActivityView, PortfolioRow, PortfolioView, PositionRow, PositionsView,
};
use defiboard_core::config::Config;
use std::time::Instant;

fn dump(width: u16, height: u16, app: &App) -> String {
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
#[ignore = "visual snapshot — run with `cargo test -- --ignored --nocapture`"]
fn snapshot_all_tabs() {
    let mut app = App::new(Config::fallback(), None);
    app.portfolio = LoadState::Ready {
        data: PortfolioView {
            owner: "H8sMJSCQxfKiFTCfDR3DUMLPwcRbM61LGFJ8N4dK3WjS".to_string(),
            sol_ui: 29554.6,
            total_usd: 4_859_592.33,
            rows: vec![
                PortfolioRow {
                    symbol_or_mint: "SOL".into(),
                    mint: "So11…1112".into(),
                    ui_amount: 29554.6,
                    usd_price: 84.79,
                    usd_value: 2_506_323.0,
                },
                PortfolioRow {
                    symbol_or_mint: "USDC".into(),
                    mint: "EPjF…Dt1v".into(),
                    ui_amount: 12345.67,
                    usd_price: 1.0,
                    usd_value: 12345.67,
                },
                PortfolioRow {
                    symbol_or_mint: "9k87fG…VnCU".into(),
                    mint: "9k87fG…VnCU".into(),
                    ui_amount: 6603.3,
                    usd_price: 0.0,
                    usd_value: 0.0,
                },
            ],
        },
        fetched_at: Instant::now(),
    };
    app.positions = LoadState::Ready {
        data: PositionsView {
            owner: "H8sMJSCQ…3WjS".to_string(),
            total_usd: 4280.13 + 42041.34,
            rows: vec![
                PositionRow {
                    kind: data::PositionKind::Clmm,
                    pool: "8sLbNZ…wxj".to_string(),
                    pair: "SOL / USDC".to_string(),
                    range: Some((-25000, -24000, true)),
                    amount_0_ui: 25.123,
                    amount_1_ui: 2150.0,
                    value_usd: 4280.13,
                },
                PositionRow {
                    kind: data::PositionKind::Amm,
                    pool: "58oQCh…YQo2".to_string(),
                    pair: "WSOL-USDC".to_string(),
                    range: None,
                    amount_0_ui: 249.27,
                    amount_1_ui: 21022.75,
                    value_usd: 42041.34,
                },
            ],
        },
        fetched_at: Instant::now(),
    };
    app.activity = LoadState::Ready {
        data: ActivityView {
            owner: "H8sM…3WjS".to_string(),
            rows: vec![
                ActivityRow {
                    signature: "4y5z2K7T3VQRr3sM2N1AmN1xzybapC8G4wEGGkZwy".into(),
                    slot: 320_456_789,
                    block_time: Some(1716000000),
                    err: false,
                },
                ActivityRow {
                    signature: "X1Q3p9N2M5K7L4j2H0vN1xzybapC8G4wEGGkZ".into(),
                    slot: 320_456_700,
                    block_time: Some(1715999000),
                    err: true,
                },
            ],
        },
        fetched_at: Instant::now(),
    };

    for tab in Tab::ALL {
        app.current_tab = tab;
        println!("\n========== {} ==========", tab.title());
        print!("{}", dump(120, 24, &app));
    }
}
