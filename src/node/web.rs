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
        .route("/explorer", get(explorer_page))
        .route("/selftest", get(selftest_page))
        .route("/static/{file}", get(asset))
}

async fn student_page() -> Html<&'static str> {
    Html(include_str!("../../web/student.html"))
}

pub async fn admin_page() -> Html<&'static str> {
    Html(include_str!("../../web/admin.html"))
}

async fn explorer_page() -> Html<&'static str> {
    Html(include_str!("../../web/explorer.html"))
}

async fn selftest_page() -> Html<&'static str> {
    Html(include_str!("../../web/selftest.html"))
}

async fn asset(Path(file): Path<String>) -> Response {
    let (body, mime) = match file.as_str() {
        "style.css" => (include_str!("../../web/style.css"), "text/css; charset=utf-8"),
        "crypto.js" => (include_str!("../../web/crypto.js"), "text/javascript; charset=utf-8"),
        "common.js" => (include_str!("../../web/common.js"), "text/javascript; charset=utf-8"),
        "student.js" => (include_str!("../../web/student.js"), "text/javascript; charset=utf-8"),
        "admin.js" => (include_str!("../../web/admin.js"), "text/javascript; charset=utf-8"),
        "explorer.js" => (include_str!("../../web/explorer.js"), "text/javascript; charset=utf-8"),
        _ => return (StatusCode::NOT_FOUND, "нет такого файла").into_response(),
    };
    ([(header::CONTENT_TYPE, mime), (header::CACHE_CONTROL, "no-cache")], body).into_response()
}
