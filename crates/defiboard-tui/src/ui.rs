//! Rendering for each tab + the chrome around them (header + tab bar + footer).

use crate::app::{App, LoadState, Tab};
use crate::data::{ActivityRow, PoolDetail, PortfolioRow, PositionRow};
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Cell, Paragraph, Row, Table, Tabs, Wrap};
use ratatui::Frame;
use std::time::Instant;

pub fn render(f: &mut Frame, app: &App) {
    let area = f.area();
    let layout = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3), // tab bar
            Constraint::Min(0),    // body
            Constraint::Length(2), // footer
        ])
        .split(area);

    render_tabs(f, app, layout[0]);
    match app.current_tab {
        Tab::Portfolio => render_portfolio(f, app, layout[1]),
        Tab::Pools => render_pools(f, app, layout[1]),
        Tab::Positions => render_positions(f, app, layout[1]),
        Tab::Activity => render_activity(f, app, layout[1]),
    }
    render_footer(f, app, layout[2]);
}

fn render_tabs(f: &mut Frame, app: &App, area: Rect) {
    let titles: Vec<Line> = Tab::ALL
        .iter()
        .enumerate()
        .map(|(i, t)| {
            Line::from(vec![
                Span::styled(format!(" {} ", i + 1), Style::default().fg(Color::DarkGray)),
                Span::raw(t.title()),
            ])
        })
        .collect();
    let tabs = Tabs::new(titles)
        .select(app.current_tab.index())
        .block(Block::default().borders(Borders::ALL).title("defiboard"))
        .highlight_style(
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        )
        .divider(Span::raw("│"));
    f.render_widget(tabs, area);
}

fn render_footer(f: &mut Frame, app: &App, area: Rect) {
    let layout = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(1), Constraint::Length(1)])
        .split(area);

    let secs = app.started_at.elapsed().as_secs();
    let up = if secs < 60 {
        format!("{secs}s")
    } else if secs < 3600 {
        format!("{}m", secs / 60)
    } else {
        format!("{}h", secs / 3600)
    };
    let status = Paragraph::new(format!(
        "status: {}   ·   rpc: {}   ·   up: {}",
        app.status, app.rpc_url, up
    ))
    .style(Style::default().fg(Color::DarkGray));
    f.render_widget(status, layout[0]);

    let keys = match app.current_tab {
        Tab::Pools => "q quit · tab/shift-tab cycle · 1-4 jump · type to enter pool addr · enter fetch · esc clear",
        _ => "q quit · tab/shift-tab cycle · 1-4 jump · j/k scroll",
    };
    let footer = Paragraph::new(keys).style(Style::default().fg(Color::DarkGray));
    f.render_widget(footer, layout[1]);
}

// --------- Portfolio ---------------------------------------------------------

fn render_portfolio(f: &mut Frame, app: &App, area: Rect) {
    let block = Block::default()
        .borders(Borders::ALL)
        .title(format!(" Portfolio  [{}] ", app.portfolio.label()));

    match &app.portfolio {
        LoadState::Idle => {
            let p = Paragraph::new("Pass --wallet <ADDR> to populate.").block(block);
            f.render_widget(p, area);
        }
        LoadState::Loading => {
            f.render_widget(loading(block, "fetching balances + prices…"), area);
        }
        LoadState::Error(e) => {
            f.render_widget(error_box(block, e), area);
        }
        LoadState::Ready { data, fetched_at } => {
            let inner = block.clone().inner(area);
            f.render_widget(block, area);
            let split = Layout::default()
                .direction(Direction::Vertical)
                .constraints([Constraint::Length(3), Constraint::Min(0)])
                .split(inner);

            let header = Paragraph::new(vec![
                Line::from(format!("wallet: {}", data.owner)),
                Line::from(vec![
                    Span::raw(format!(
                        "SOL: {:.4}   total: ${:.2}   ",
                        data.sol_ui, data.total_usd
                    )),
                    age(*fetched_at),
                ]),
            ]);
            f.render_widget(header, split[0]);

            render_portfolio_table(f, &data.rows, app.portfolio_cursor, split[1]);
        }
    }
}

fn render_portfolio_table(f: &mut Frame, rows: &[PortfolioRow], cursor: usize, area: Rect) {
    let header = Row::new(vec!["", "asset", "amount", "price", "value"]).style(
        Style::default()
            .fg(Color::DarkGray)
            .add_modifier(Modifier::BOLD),
    );
    let body: Vec<Row> = rows
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let marker = if i == cursor { "▸" } else { " " };
            let style = if i == cursor {
                Style::default()
                    .fg(Color::Cyan)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default()
            };
            Row::new(vec![
                Cell::from(marker),
                Cell::from(r.symbol_or_mint.clone()),
                Cell::from(format!("{:.6}", r.ui_amount)),
                Cell::from(format!("${:.4}", r.usd_price)),
                Cell::from(format!("${:.2}", r.usd_value)),
            ])
            .style(style)
        })
        .collect();

    let table = Table::new(
        body,
        [
            Constraint::Length(2),
            Constraint::Length(16),
            Constraint::Length(20),
            Constraint::Length(14),
            Constraint::Length(16),
        ],
    )
    .header(header);
    f.render_widget(table, area);
}

// --------- Pools (interactive input) -----------------------------------------

fn render_pools(f: &mut Frame, app: &App, area: Rect) {
    let block = Block::default()
        .borders(Borders::ALL)
        .title(format!(" Pools  [{}] ", app.pool_detail.label()));
    let inner = block.clone().inner(area);
    f.render_widget(block, area);

    let split = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(3), Constraint::Min(0)])
        .split(inner);

    let input = Paragraph::new(vec![
        Line::from("Enter pool address (AMM v4 or CLMM), then press Enter:"),
        Line::from(vec![
            Span::styled("> ", Style::default().fg(Color::Cyan)),
            Span::raw(&app.pool_input),
            Span::styled("█", Style::default().fg(Color::Cyan)),
        ]),
    ]);
    f.render_widget(input, split[0]);

    match &app.pool_detail {
        LoadState::Idle => {
            let p = Paragraph::new("Try: 58oQChx4yWmvKdwLLZzBi4ChoCc2fqCUWBkwMihLYQo2 (SOL-USDC AMM v4)\n     8sLbNZoA1cfnvMJLPfp98ZLAnFSYCFApfJKMbiXNLwxj (SOL-USDC CLMM)")
                .style(Style::default().fg(Color::DarkGray));
            f.render_widget(p, split[1]);
        }
        LoadState::Loading => {
            f.render_widget(
                Paragraph::new("fetching…").style(Style::default().fg(Color::Yellow)),
                split[1],
            );
        }
        LoadState::Error(e) => {
            f.render_widget(
                Paragraph::new(e.as_str())
                    .style(Style::default().fg(Color::Red))
                    .wrap(Wrap { trim: true }),
                split[1],
            );
        }
        LoadState::Ready { data, .. } => render_pool_detail(f, data, split[1]),
    }
}

fn render_pool_detail(f: &mut Frame, d: &PoolDetail, area: Rect) {
    let lines: Vec<Line> = match d {
        PoolDetail::Amm {
            pool,
            coin_mint,
            pc_mint,
            coin_ui,
            pc_ui,
            price,
            tvl_usd,
        } => vec![
            Line::from(format!("Raydium AMM v4: {pool}")),
            Line::from(""),
            Line::from(format!("coin mint:  {coin_mint}")),
            Line::from(format!("pc mint:    {pc_mint}")),
            Line::from(format!("coin reserve: {coin_ui:.6}")),
            Line::from(format!("pc reserve:   {pc_ui:.6}")),
            Line::from(format!("price (pc/coin): {price:.6}")),
            Line::from(Span::styled(
                format!("TVL: ${tvl_usd:.2}"),
                Style::default()
                    .fg(Color::Green)
                    .add_modifier(Modifier::BOLD),
            )),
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
            Line::from(format!("Raydium CLMM: {pool}")),
            Line::from(""),
            Line::from(format!("token_0:  {token_0}")),
            Line::from(format!("token_1:  {token_1}")),
            Line::from(format!("liquidity:    {liquidity}")),
            Line::from(format!("tick_current: {tick_current}")),
            Line::from(format!("tick_spacing: {tick_spacing}")),
            Line::from(Span::styled(
                format!("price (t1/t0): {price_ui:.6}"),
                Style::default()
                    .fg(Color::Green)
                    .add_modifier(Modifier::BOLD),
            )),
        ],
    };
    f.render_widget(Paragraph::new(lines), area);
}

// --------- Positions ---------------------------------------------------------

fn render_positions(f: &mut Frame, app: &App, area: Rect) {
    let block = Block::default()
        .borders(Borders::ALL)
        .title(format!(" Positions  [{}] ", app.positions.label()));

    match &app.positions {
        LoadState::Idle => {
            f.render_widget(Paragraph::new("Pass --wallet <ADDR>.").block(block), area);
        }
        LoadState::Loading => {
            f.render_widget(
                loading(block, "scanning NFTs → derived position PDAs…"),
                area,
            );
        }
        LoadState::Error(e) => {
            f.render_widget(error_box(block, e), area);
        }
        LoadState::Ready { data, fetched_at } => {
            let inner = block.clone().inner(area);
            f.render_widget(block, area);
            let split = Layout::default()
                .direction(Direction::Vertical)
                .constraints([Constraint::Length(2), Constraint::Min(0)])
                .split(inner);

            let header = Paragraph::new(Line::from(vec![
                Span::raw(format!(
                    "{} positions  total: ${:.2}   ",
                    data.rows.len(),
                    data.total_usd
                )),
                age(*fetched_at),
            ]));
            f.render_widget(header, split[0]);

            if data.rows.is_empty() {
                f.render_widget(
                    Paragraph::new("No Raydium CLMM positions found.")
                        .style(Style::default().fg(Color::DarkGray)),
                    split[1],
                );
            } else {
                render_positions_table(f, &data.rows, app.positions_cursor, split[1]);
            }
        }
    }
}

fn render_positions_table(f: &mut Frame, rows: &[PositionRow], cursor: usize, area: Rect) {
    let header = Row::new(vec![
        "", "kind", "pool", "pair", "ticks", "range", "amounts", "value",
    ])
    .style(
        Style::default()
            .fg(Color::DarkGray)
            .add_modifier(Modifier::BOLD),
    );
    let body: Vec<Row> = rows
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let marker = if i == cursor { "▸" } else { " " };
            // CLMM rows show tick range + in-range marker; AMM rows just say "—".
            let (ticks_cell, range_cell, range_style) = match r.range {
                Some((lo, hi, in_range)) => (
                    format!("[{lo}, {hi}]"),
                    if in_range { "✓" } else { "✗" }.to_string(),
                    if in_range {
                        Style::default().fg(Color::Green)
                    } else {
                        Style::default().fg(Color::Red)
                    },
                ),
                None => (
                    "—".to_string(),
                    "—".to_string(),
                    Style::default().fg(Color::DarkGray),
                ),
            };
            let row_style = if i == cursor {
                Style::default()
                    .fg(Color::Cyan)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default()
            };
            Row::new(vec![
                Cell::from(marker),
                Cell::from(r.kind.label()),
                Cell::from(r.pool.clone()),
                Cell::from(r.pair.clone()),
                Cell::from(ticks_cell),
                Cell::from(range_cell).style(range_style),
                Cell::from(format!("{:.3} / {:.3}", r.amount_0_ui, r.amount_1_ui)),
                Cell::from(format!("${:.2}", r.value_usd)),
            ])
            .style(row_style)
        })
        .collect();
    let table = Table::new(
        body,
        [
            Constraint::Length(2),
            Constraint::Length(5), // kind
            Constraint::Length(13),
            Constraint::Length(18),
            Constraint::Length(18),
            Constraint::Length(6),
            Constraint::Length(22),
            Constraint::Length(14),
        ],
    )
    .header(header);
    f.render_widget(table, area);
}

// --------- Activity ----------------------------------------------------------

fn render_activity(f: &mut Frame, app: &App, area: Rect) {
    let block = Block::default()
        .borders(Borders::ALL)
        .title(format!(" Activity  [{}] ", app.activity.label()));
    match &app.activity {
        LoadState::Idle => {
            f.render_widget(Paragraph::new("Pass --wallet <ADDR>.").block(block), area);
        }
        LoadState::Loading => {
            f.render_widget(loading(block, "fetching signatures…"), area);
        }
        LoadState::Error(e) => {
            f.render_widget(error_box(block, e), area);
        }
        LoadState::Ready { data, fetched_at } => {
            let inner = block.clone().inner(area);
            f.render_widget(block, area);
            let split = Layout::default()
                .direction(Direction::Vertical)
                .constraints([Constraint::Length(1), Constraint::Min(0)])
                .split(inner);

            f.render_widget(
                Paragraph::new(Line::from(vec![
                    Span::raw(format!("{} recent txs   ", data.rows.len())),
                    age(*fetched_at),
                ])),
                split[0],
            );
            render_activity_table(f, &data.rows, split[1]);
        }
    }
}

fn render_activity_table(f: &mut Frame, rows: &[ActivityRow], area: Rect) {
    let header = Row::new(vec!["status", "slot", "block time", "signature"]).style(
        Style::default()
            .fg(Color::DarkGray)
            .add_modifier(Modifier::BOLD),
    );
    let body: Vec<Row> = rows
        .iter()
        .map(|r| {
            let (status, style) = if r.err {
                ("ERR", Style::default().fg(Color::Red))
            } else {
                ("OK", Style::default().fg(Color::Green))
            };
            let bt = r
                .block_time
                .map(chrono_like)
                .unwrap_or_else(|| "—".to_string());
            Row::new(vec![
                Cell::from(status).style(style),
                Cell::from(r.slot.to_string()),
                Cell::from(bt),
                Cell::from(short_sig(&r.signature)),
            ])
        })
        .collect();
    let table = Table::new(
        body,
        [
            Constraint::Length(7),
            Constraint::Length(14),
            Constraint::Length(22),
            Constraint::Min(20),
        ],
    )
    .header(header);
    f.render_widget(table, area);
}

// --------- shared bits -------------------------------------------------------

fn loading<'a>(block: Block<'a>, msg: &'a str) -> Paragraph<'a> {
    Paragraph::new(msg)
        .style(Style::default().fg(Color::Yellow))
        .block(block)
}

fn error_box<'a>(block: Block<'a>, msg: &'a str) -> Paragraph<'a> {
    Paragraph::new(msg)
        .style(Style::default().fg(Color::Red))
        .wrap(Wrap { trim: true })
        .block(block)
}

fn age(t: Instant) -> Span<'static> {
    let secs = t.elapsed().as_secs();
    Span::styled(
        format!("(updated {}s ago)", secs),
        Style::default().fg(Color::DarkGray),
    )
}

fn chrono_like(unix: i64) -> String {
    // Quick HH:MM:SS in UTC without pulling chrono.
    let secs = unix.max(0) as u64;
    let days = secs / 86_400;
    let secs_today = secs % 86_400;
    let h = secs_today / 3600;
    let m = (secs_today % 3600) / 60;
    let s = secs_today % 60;
    format!("d{days} {:02}:{:02}:{:02}Z", h, m, s)
}

fn short_sig(s: &str) -> String {
    if s.len() > 18 {
        format!("{}…{}", &s[..10], &s[s.len() - 6..])
    } else {
        s.to_string()
    }
}
