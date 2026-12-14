//! HTML-страницы и статика. Файлы из `web/` вшиты в бинарник,
//! поэтому узлу для работы не нужен каталог с исходниками.

use std::sync::Arc;

use axum::Router;
use axum::extract::Path;
use axum::http::{StatusCode, header};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::get;

use super::Node;

pub fn routes() -> Router<Arc<Node>> {
    Router::new()
        .route("/", get(student_page))
        .route("/checkin", get(student_page))
        .route("/admin", get(admin_page))
        .route("/partner", get(partner_page))
        .route("/explorer", get(explorer_page))
        .route("/selftest", get(selftest_page))
        .route("/verify", get(verify_page))
        .route("/static/{file}", get(asset))
        .route("/manifest.webmanifest", get(manifest))
        // Service worker должен лежать в корне, чтобы управлять всей страницей.
        .route("/sw.js", get(service_worker))
}

async fn manifest() -> Response {
    (
        [(header::CONTENT_TYPE, "application/manifest+json; charset=utf-8")],
        include_str!("../../web/manifest.webmanifest"),
    )
        .into_response()
}

async fn service_worker() -> Response {
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8"), (header::CACHE_CONTROL, "no-cache")],
        include_str!("../../web/sw.js"),
    )
        .into_response()
}

async fn student_page() -> Html<&'static str> {
    Html(include_str!("../../web/student.html"))
}

async fn admin_page() -> Html<&'static str> {
    Html(include_str!("../../web/admin.html"))
}

async fn explorer_page() -> Html<&'static str> {
    Html(include_str!("../../web/explorer.html"))
}

async fn selftest_page() -> Html<&'static str> {
    Html(include_str!("../../web/selftest.html"))
}

async fn partner_page() -> Html<&'static str> {
    Html(include_str!("../../web/partner.html"))
}

async fn verify_page() -> Html<&'static str> {
    Html(include_str!("../../web/verify.html"))
}

async fn asset(Path(file): Path<String>) -> Response {
    let image: Option<&'static [u8]> = match file.as_str() {
        "icon-192.png" => Some(include_bytes!("../../web/icon-192.png")),
        "icon-512.png" => Some(include_bytes!("../../web/icon-512.png")),
        "apple-touch-icon.png" => Some(include_bytes!("../../web/apple-touch-icon.png")),
        _ => None,
    };
    if let Some(bytes) = image {
        return ([(header::CONTENT_TYPE, "image/png"), (header::CACHE_CONTROL, "max-age=86400")], bytes).into_response();
    }
    let (body, mime) = match file.as_str() {
        "style.css" => (include_str!("../../web/style.css"), "text/css; charset=utf-8"),
        "crypto.js" => (include_str!("../../web/crypto.js"), "text/javascript; charset=utf-8"),
        "common.js" => (include_str!("../../web/common.js"), "text/javascript; charset=utf-8"),
        "student.js" => (include_str!("../../web/student.js"), "text/javascript; charset=utf-8"),
        "admin.js" => (include_str!("../../web/admin.js"), "text/javascript; charset=utf-8"),
        "explorer.js" => (include_str!("../../web/explorer.js"), "text/javascript; charset=utf-8"),
        "cases.js" => (include_str!("../../web/cases.js"), "text/javascript; charset=utf-8"),
        "ballot.js" => (include_str!("../../web/ballot.js"), "text/javascript; charset=utf-8"),
        "cabinet.js" => (include_str!("../../web/cabinet.js"), "text/javascript; charset=utf-8"),
        "stats.js" => (include_str!("../../web/stats.js"), "text/javascript; charset=utf-8"),
        _ => return (StatusCode::NOT_FOUND, "нет такого файла").into_response(),
    };
    ([(header::CONTENT_TYPE, mime), (header::CACHE_CONTROL, "no-cache")], body).into_response()
}
