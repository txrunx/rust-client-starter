//! A board for people without an account. The secret in the address is their key.

use super::pages::{board_view, range_form};
use super::*;
use crate::ui::{brand, error_text, framed, PageResult};
use axum::http::StatusCode;
use axum::response::Response;
use maud::html;

async fn shared_page(State(app): State<App>, Path(token): Path<String>, Query(range): Query<Range>) -> PageResult<Response> {
    let boards: Vec<Board> = app.db.read(|r| r.list(BOARDS))?;
    let board = require(boards.into_iter().find(|b| b.share.as_deref() == Some(token.as_str())), "Board")?;
    let (days, error) = match range.days(Date::today(&app.config)) { Ok(days) => (days, String::new()), Err(e) => (None, e.message) };
    let shown = show_board(&app, &board, days).await?;
    let body = html! { div class="shared-board" {
        (brand(&app))
        div class="head" { div { h1 { (board.name) } } span class="spacer" {} (range_form(&range)) }
        (error_text(&error))
        (board_view(&app, &shown, days, None))
    } };
    Ok(framed(&app, StatusCode::OK, crate::ui::bare(&app, &board.name, Some(600), body)))
}

pub fn routes() -> Router<App> {
    Router::new().route("/board/{token}", get(shared_page))
}
