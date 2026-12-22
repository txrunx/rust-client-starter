//! Simple tables that flows fill, like a list of orders.

use super::*;
use fill::text_of;

const TABLES: &str = "flows_tables";
/// (table, row) -> values by column, as JSON.
const ROWS: TableDefinition<(u64, u64), &[u8]> = TableDefinition::new("flows_rows");
const MOST_TABLES: usize = 100;
const MOST_COLUMNS: usize = 60;
const MOST_ROWS: u64 = 100_000;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Table {
    pub id: u64,
    pub name: String,
    /// In the order in which they first came. The first one is always the time.
    pub columns: Vec<String>,
    /// The number of the last row.
    pub last: u64,
}

pub type Row = Map<String, Value>;
pub const ADDED: &str = "Added";

pub fn create_tables(w: &Writer) -> Result<()> {
    w.0.open_table(ROWS)?;
    Ok(())
}

fn by_name(tables: Vec<Table>, name: &str) -> Option<Table> {
    tables.into_iter().find(|t| t.name.to_lowercase() == name.trim().to_lowercase())
}

/// Adds a row. A table or column that is new is made on the way.
pub fn add(app: &App, name: &str, values: &[(String, Value)]) -> Result<u64> {
    app.db.write(|w| {
        let tables = w.list::<Table>(TABLES)?;
        let count = tables.len();
        let mut table = match by_name(tables, name) {
            Some(table) => table,
            None if count >= MOST_TABLES => return Err(AppError::invalid("There are too many tables")),
            None => Table { id: w.next_id(TABLES)?, name: required(name, "Table", 60)?, columns: vec![ADDED.into()], last: 0 },
        };
        let mut row = Row::new();
        row.insert(ADDED.into(), crate::clock::time(&app.config, now_ms()).into());
        for (column, value) in values {
            let known = table.columns.iter().find(|c| c.to_lowercase() == column.to_lowercase()).cloned();
            let column = known.unwrap_or_else(|| { table.columns.push(column.clone()); column.clone() });
            // Cells are for reading, so lists become text.
            let value = match value { Value::Array(_) | Value::Object(_) => steps::cut(&text_of(value), 2000).into(), Value::String(s) => steps::cut(s, 2000).into(), v => v.clone() };
            row.insert(column, value);
        }
        if table.columns.len() > MOST_COLUMNS { return Err(AppError::invalid("The table has too many columns")) }
        table.last += 1;
        let mut rows = w.0.open_table(ROWS)?;
        rows.insert((table.id, table.last), serde_json::to_vec(&row)?.as_slice())?;
        // The oldest row makes room.
        if table.last > MOST_ROWS { rows.remove((table.id, table.last - MOST_ROWS))?; }
        drop(rows);
        w.put(TABLES, table.id, &table)?;
        Ok(table.last)
    })
}

/// The newest row with this value, or nothing.
pub fn find(app: &App, name: &str, column: &str, value: &str) -> Result<Option<Row>> {
    app.db.read(|r| {
        let Some(table) = by_name(r.list(TABLES)?, name) else { return Ok(None) };
        let Some(column) = table.columns.iter().find(|c| c.to_lowercase() == column.trim().to_lowercase()) else { return Ok(None) };
        let rows = r.0.open_table(ROWS)?;
        for row in rows.range((table.id, 0)..=(table.id, u64::MAX))?.rev() {
            let row: Row = serde_json::from_slice(row?.1.value())?;
            if row.get(column).is_some_and(|v| text_of(v).trim() == value.trim()) { return Ok(Some(row)) }
        }
        Ok(None)
    })
}

pub fn list(r: &Reader) -> Result<Vec<Table>> {
    r.list(TABLES)
}

pub fn load(r: &Reader, id: u64) -> Result<Table> {
    require(r.get(TABLES, id)?, "Table")
}

pub fn count(r: &Reader, id: u64) -> Result<usize> {
    Ok(r.0.open_table(ROWS)?.range((id, 0)..=(id, u64::MAX))?.count())
}

/// The newest rows first.
pub fn rows(r: &Reader, id: u64, most: usize) -> Result<Vec<(u64, Row)>> {
    let rows = r.0.open_table(ROWS)?;
    let range = rows.range((id, 0)..=(id, u64::MAX))?;
    range.rev().take(most).map(|row| { let (key, row) = row?; Ok((key.value().1, serde_json::from_slice(row.value())?)) }).collect()
}

pub fn remove_row(app: &App, id: u64, row: u64) -> Result<()> {
    app.db.write(|w| {
        let existed = w.0.open_table(ROWS)?.remove((id, row))?.is_some();
        if existed { Ok(()) } else { Err(AppError::not_found("Row")) }
    })
}

pub fn remove(app: &App, id: u64) -> Result<()> {
    app.db.write(|w| {
        if !w.delete(TABLES, id)? { return Err(AppError::not_found("Table")) }
        w.0.open_table(ROWS)?.retain_in((id, 0)..=(id, u64::MAX), |_, _| false)?;
        Ok(())
    })
}
