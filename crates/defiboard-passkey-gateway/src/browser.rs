//! Wrapper around `webbrowser` so tests can stub it out.

use anyhow::Result;

/// Open a URL in the user's default browser. Returns `Ok` once the launcher
/// hands off — does NOT wait for the user to close the browser.
pub fn open(url: &str) -> Result<()> {
    webbrowser::open(url).map_err(|e| anyhow::anyhow!("open browser: {e}"))?;
    Ok(())
}

/// Variant that takes a closure so tests can swap it out. Production code
/// passes `open` here; tests pass a no-op.
pub type BrowserOpener = std::sync::Arc<dyn Fn(&str) -> Result<()> + Send + Sync>;

pub fn real_opener() -> BrowserOpener {
    std::sync::Arc::new(|url: &str| open(url))
}

#[cfg(test)]
pub fn noop_opener() -> BrowserOpener {
    std::sync::Arc::new(|_url: &str| Ok(()))
}
