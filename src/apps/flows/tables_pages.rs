//! The tables that flows fill, and the secrets they use.

use super::fill::text_of;
use super::tables::Table;
use super::*;
use crate::export::{csv_file, Cell};
use crate::ui::{confirm, error_text, field, heading, Page, PageResult, Visitor};
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
use maud::{html, Markup};

const MOST_SHOWN: usize = 200;

fn page<'a>(title: &'a str, current: &'a str) -> Page<'a> {
    Page { title, current, refresh_secs: None }
}

async fn tables_page(State(app): State<App>, Visitor(user): Visitor) -> PageResult {
    user.need(Role::Editor)?;
    let all: Vec<(Table, usize)> = app.db.read(|r| tables::list(r)?.into_iter().map(|t| { let n = tables::count(r, t.id)?; Ok((t, n)) }).collect())?;
    Ok(page("Tables", "/flows/tables").show(&app, &user, html! {
        (heading("Tables", "Rows that your automations wrote down", html! {}))
        @if all.is_empty() { div class="card empty" { h2 { "There are no tables yet" } p class="muted" { "The step \"Add a row to a table\" makes one." } } }
        @else { div class="card" { table { thead { tr { th { "Table" } th class="num" { "Rows" } } } tbody { @for (t, n) in &all { tr { td { a href={ "/flows/tables/" (t.id) } { (t.name) } } td class="num" { (n) } } } } } } }
    }))
}

async fn table_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult {
    user.need(Role::Editor)?;
    let (table, rows, count) = app.db.read(|r| Ok((tables::load(r, id)?, tables::rows(r, id, MOST_SHOWN)?, tables::count(r, id)?)))?;
    let actions = html! { div class="row" { a class="btn" href={ "/flows/tables/" (id) "/csv" } { "Download for Excel" } a class="btn danger" href={ "/flows/tables/" (id) "/delete" } { "Delete" } } };
    let subtitle = if count > rows.len() { format!("The newest {} of {count} rows", rows.len()) } else { format!("{count} row{}", if count == 1 { "" } else { "s" }) };
    Ok(page(&table.name, "/flows/tables").show(&app, &user, html! {
        (heading(&table.name, &subtitle, actions))
        div class="card scroll" { table {
            thead { tr { @for c in &table.columns { th { (c) } } th { "" } } }
            tbody { @for (n, row) in &rows { tr {
                @for c in &table.columns { td { (steps::short(&row.get(c).map_or(String::new(), text_of), 120)) } }
                td class="num" { form method="post" action={ "/flows/tables/" (id) "/rows/" (n) "/delete" } { button class="link small" aria-label={ "Delete row " (n) } { "Delete" } } }
            } } }
        } }
    }))
}

async fn table_csv(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Response> {
    user.need(Role::Editor)?;
    let (table, rows) = app.db.read(|r| Ok((tables::load(r, id)?, tables::rows(r, id, usize::MAX)?)))?;
    let titles = table.columns.iter().map(|c| crate::export::quoted(c)).collect::<Vec<_>>().join(",");
    // Numbers stay numbers, everything else is quoted.
    let texts: Vec<Vec<(bool, String)>> = rows.iter().rev().map(|(_, row)| table.columns.iter().map(|c| row.get(c).map_or((false, String::new()), |v| (v.is_number(), text_of(v)))).collect()).collect();
    let cells = texts.iter().map(|row| row.iter().map(|(is_number, t)| if *is_number { Cell::Plain(t.clone()) } else { Cell::Text(t) }).collect());
    Ok(csv_file(&format!("table-{id}.csv"), &titles, cells))
}

async fn delete_row(State(app): State<App>, Visitor(user): Visitor, Path((id, row)): Path<(u64, u64)>) -> PageResult<Redirect> {
    user.need(Role::Editor)?;
    tables::remove_row(&app, id, row)?;
    Ok(Redirect::to(&format!("/flows/tables/{id}")))
}

async fn delete_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult {
    user.need(Role::Editor)?;
    let table = app.db.read(|r| tables::load(r, id))?;
    let text = format!("\"{}\" and all its rows are deleted for good. An automation that uses it makes a new, empty one.", table.name);
    Ok(page("Delete table", "/flows/tables").show(&app, &user, confirm("Delete this table?", &text, "Delete", &format!("/flows/tables/{id}"))))
}

async fn delete_table(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Redirect> {
    user.need(Role::Editor)?;
    tables::remove(&app, id)?;
    Ok(Redirect::to("/flows/tables"))
}

// ---- Secrets ----

#[derive(Default, Deserialize)]
#[serde(default)]
struct SecretForm { name: String, value: String }

fn secrets_view(app: &App, user: &User, name: &str, error: &str) -> Result<Markup> {
    let all = app.db.read(secrets)?;
    Ok(page("Secrets", "/flows/secrets").show(app, user, html! {
        (heading("Secrets", "Keys and webhook addresses for your automations", html! {}))
        div class="card" {
            p class="muted" { "Steps use them as " span class="copy" { "{{secret.name}}" } ". A saved value is never shown again, and the history hides it. Someone who can edit automations can still send it somewhere, so only make people editors that you trust." }
            @if !all.is_empty() { table class="note" { tbody { @for name in all.keys() { tr {
                td { span class="copy" { "{{secret." (name) "}}" } }
                td class="num" { form method="post" action={ "/flows/secrets/" (name) "/delete" } { button class="link small" aria-label={ "Delete " (name) } { "Delete" } } }
            } } } } }
        }
        form method="post" class="card narrow" {
            h2 { "Add or replace" }
            (field("Name", "name", name).hint("Letters, digits and _, like \"chat\" or \"shop_key\"."))
            (field("Value", "value", "").password("off"))
            (error_text(error))
            button class="btn primary" { "Save" }
        }
    }))
}

async fn secrets_page(State(app): State<App>, Visitor(user): Visitor) -> PageResult {
    user.need(Role::Editor)?;
    Ok(secrets_view(&app, &user, "", "")?)
}

async fn secrets_form(State(app): State<App>, Visitor(user): Visitor, Form(form): Form<SecretForm>) -> PageResult<Response> {
    user.need(Role::Editor)?;
    match save_secret(&app, &form.name, &form.value) {
        Ok(()) => Ok(Redirect::to("/flows/secrets").into_response()),
        Err(e) => Ok((e.status, secrets_view(&app, &user, &form.name, &e.message)?).into_response()),
    }
}

async fn delete_secret_form(State(app): State<App>, Visitor(user): Visitor, Path(name): Path<String>) -> PageResult<Redirect> {
    user.need(Role::Editor)?;
    remove_secret(&app, &name)?;
    Ok(Redirect::to("/flows/secrets"))
}

pub fn routes() -> Router<App> {
    Router::new()
        .route("/flows/tables", get(tables_page))
        .route("/flows/tables/{id}", get(table_page))
        .route("/flows/tables/{id}/csv", get(table_csv))
        .route("/flows/tables/{id}/delete", get(delete_page).post(delete_table))
        .route("/flows/tables/{id}/rows/{row}/delete", post(delete_row))
        .route("/flows/secrets", get(secrets_page).post(secrets_form))
        .route("/flows/secrets/{name}/delete", post(delete_secret_form))
}
