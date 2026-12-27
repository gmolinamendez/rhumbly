//! Offline static assets for the local graph explorer UI (FR-14, §6).

use crate::http::Response;

/// Embedded offline HTML shell.
pub const INDEX_HTML: &str = include_str!("../assets/index.html");
/// Embedded offline JavaScript application.
pub const APP_JS: &str = include_str!("../assets/app.js");
/// Embedded offline stylesheet.
pub const STYLE_CSS: &str = include_str!("../assets/style.css");

/// Serves static UI assets if `path` matches `/`, `/app.js`, or `/style.css`.
pub fn serve_asset(path: &str) -> Option<Response> {
    match path {
        "/" => Some(Response::asset("text/html; charset=utf-8", INDEX_HTML)),
        "/app.js" => Some(Response::asset(
            "application/javascript; charset=utf-8",
            APP_JS,
        )),
        "/style.css" => Some(Response::asset("text/css; charset=utf-8", STYLE_CSS)),
        _ => None,
    }
}
