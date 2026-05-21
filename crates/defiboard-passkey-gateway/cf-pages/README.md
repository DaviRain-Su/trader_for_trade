# defiboard auth bridge (Cloudflare Pages)

Static site that serves the Turnkey passkey bridge HTML for defiboard.
**One file** — `index.html` — plus `_headers` for browser security/permission policy.

Production URL: `https://defiboard.davirain.xyz`

## How a passkey login flows through this site

```
defiboard CLI (Rust)
       │ binds 127.0.0.1:62912
       │ opens browser to:
       ▼
https://defiboard.davirain.xyz/?state=…&callback=http://127.0.0.1:62912/turnkey-callback&org_id=…&auth_proxy_config_id=…&expires_in=1800
       │
       │ user clicks "Sign in with passkey"
       │ WebAuthn ceremony binds credential to rpId = defiboard.davirain.xyz
       │ Turnkey Auth Proxy creates / authenticates user
       │
       │ POSTs creds + Solana pubkey to callback URL (cross-origin to localhost,
       │ allowed because Chrome/Firefox treat 127.0.0.1 as a "potentially
       │ trustworthy origin" and the local gateway sends matching CORS headers)
       ▼
defiboard CLI (Rust) receives, stores in macOS Keychain, exits
```

## Deploying to Cloudflare Pages

### One-time setup (do this once)

1. Log into Cloudflare dashboard.
2. **Workers & Pages → Create application → Pages → Direct Upload** (don't need Git).
3. Project name: `defiboard-auth` (anything; this is internal).
4. Upload: drag this whole `cf-pages/` folder into the upload box.
5. After deploy finishes, you'll get a `*.pages.dev` URL — verify the bridge loads there in a browser, you should see the "Sign in to defiboard" page (it'll fail in actual usage because no URL params, but the page rendering proves the static deploy works).
6. **Custom domains** tab → **Set up a custom domain** → enter `defiboard.davirain.xyz`.
7. Cloudflare auto-creates the DNS record (assuming `davirain.xyz` is in the same Cloudflare zone — if not, follow the CNAME / TXT instructions).
8. Cloudflare auto-issues HTTPS cert. Takes ~30 seconds.
9. Verify `https://defiboard.davirain.xyz` loads the bridge page.

### Updating the bridge later

After edits to `assets/turnkey_bridge.html`, sync the cf-pages copy:

```bash
cp crates/defiboard-passkey-gateway/assets/turnkey_bridge.html \
   crates/defiboard-passkey-gateway/cf-pages/index.html
```

Then re-upload via Cloudflare dashboard (Direct Upload → drag new folder),
or push to a connected GitHub repo if you set up Git integration.

## Why this is hosted publicly (security note)

This HTML contains **no secrets**. It does, however, run inside the user's
browser AND has the authority to ask Turnkey to perform actions on the user's
behalf (via Auth Proxy). If someone compromises this hosted file, they could
swap in a malicious JS that exfiltrates session credentials at signing time.

Mitigations:
- Cloudflare Pages access is controlled by the Cloudflare account owner.
- `Permissions-Policy` header makes WebAuthn unavailable on iframes embedding this page from foreign origins.
- The user's signing key never leaves Turnkey's HSM regardless — the worst a compromised page can do is steal a short-lived (30-min default) session key, not the user's underlying Solana key.

If you ever want stronger guarantees, mirror the page in a separate
read-only-by-app-owner storage (e.g. S3 + Cloudfront, or build into a binary
the user runs locally), but the practical risk here is the same as any
production web app's static asset hosting.
