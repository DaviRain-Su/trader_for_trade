//! Background data fetchers for the TUI. The actual fetch logic + view types
//! live in the shared `defiboard-data` crate; this module re-exports those and
//! adds the TUI-specific Tokio task spawners that push `AppEvent`s into the
//! main-loop channel.

use crate::event::AppEvent;
use defiboard_core::rpc::DefiboardRpc;
use defiboard_prices::PriceSource;
use solana_sdk::pubkey::Pubkey;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc::UnboundedSender;

pub use defiboard_data::{
    fetch_pool_detail, ActivityRow, ActivityView, PoolDetail, PortfolioRow, PortfolioView,
    PositionRow, PositionsView,
};

pub fn spawn_portfolio(
    rpc: Arc<DefiboardRpc>,
    prices: Arc<PriceSource>,
    owner: Pubkey,
    tx: UnboundedSender<AppEvent>,
    interval: Duration,
) {
    tokio::spawn(async move {
        loop {
            let res = defiboard_data::fetch_portfolio(&rpc, &prices, &owner).await;
            let _ = tx.send(AppEvent::PortfolioReady(res));
            tokio::time::sleep(interval).await;
        }
    });
}

pub fn spawn_positions(
    rpc: Arc<DefiboardRpc>,
    prices: Arc<PriceSource>,
    owner: Pubkey,
    tx: UnboundedSender<AppEvent>,
    interval: Duration,
) {
    tokio::spawn(async move {
        loop {
            let res = defiboard_data::fetch_positions(&rpc, &prices, &owner).await;
            let _ = tx.send(AppEvent::PositionsReady(res));
            tokio::time::sleep(interval).await;
        }
    });
}

pub fn spawn_activity(
    rpc: Arc<DefiboardRpc>,
    owner: Pubkey,
    tx: UnboundedSender<AppEvent>,
    interval: Duration,
) {
    tokio::spawn(async move {
        loop {
            let res = defiboard_data::fetch_activity(&rpc, &owner).await;
            let _ = tx.send(AppEvent::ActivityReady(res));
            tokio::time::sleep(interval).await;
        }
    });
}
