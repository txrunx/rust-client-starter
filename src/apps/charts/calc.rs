//! Turns a table into the numbers of a chart.

use super::table::Cells;
use super::Data;
use crate::date::{Date, MONTHS};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};

const MOST_SERIES: usize = 8;
const MOST_POINTS: usize = 400;
pub const OTHER: &str = "Other";

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Shape {
    Number,
    #[default]
    Bars,
    Lines,
    List,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum How {
    #[default]
    Count,
    Sum,
    Average,
    Least,
    Most,
    /// How many different values there are.
    Different,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Step {
    /// By how long the time is.
    #[default]
    Auto,
    Day,
    Week,
    Month,
    Quarter,
    Year,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Op {
    #[default]
    Is,
    Not,
    Has,
    Min,
    Max,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Filter {
    pub column: String,
    pub op: Op,
    pub value: String,
}

/// What a chart shows. Columns are known by their names, so a new file can have them in another order.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Spec {
    pub shape: Shape,
    pub how: How,
    pub what: String,
    pub by: String,
    pub step: Step,
    pub split: String,
    pub filters: Vec<Filter>,
    /// How many bars, before the rest is put together. 0 means 10.
    pub most: usize,
}

pub struct Row {
    pub label: String,
    /// For the axis.
    pub short: String,
    /// One for each series.
    pub values: Vec<Option<f64>>,
    /// A period that isn't over yet, or that the chosen days cut off.
    pub part: bool,
}

pub struct Answer {
    pub rows: Vec<Row>,
    /// Empty when nothing is split.
    pub series: Vec<String>,
    pub unit: String,
    pub is_time: bool,
    /// Parts can be added up to a whole.
    pub adds_up: bool,
}

#[derive(Clone, Default)]
struct Sum {
    rows: usize,
    count: usize,
    sum: f64,
    least: Option<f64>,
    most: Option<f64>,
    seen: HashSet<u64>,
}

impl Sum {
    fn add(&mut self, value: Option<f64>) {
        self.rows += 1;
        let Some(v) = value else { return };
        self.count += 1;
        self.sum += v;
        self.least = Some(self.least.map_or(v, |l| l.min(v)));
        self.most = Some(self.most.map_or(v, |m| m.max(v)));
    }

    fn merge(&mut self, other: Self) {
        self.rows += other.rows;
        self.count += other.count;
        self.sum += other.sum;
        self.least = [self.least, other.least].into_iter().flatten().reduce(f64::min);
        self.most = [self.most, other.most].into_iter().flatten().reduce(f64::max);
        self.seen.extend(other.seen);
    }

    fn value(&self, how: How) -> Option<f64> {
        match how {
            How::Count => Some(self.rows as f64),
            How::Sum => Some(self.sum),
            How::Average => (self.count > 0).then(|| self.sum / self.count as f64),
            How::Least => self.least,
            How::Most => self.most,
            How::Different => Some(self.seen.len() as f64),
        }
    }
}

fn hash(value: impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}

/// Refuses rows that a filter leaves out.
fn passes(cells: &Cells, row: usize, filter: &Filter) -> Result<bool, String> {
    let wrong = |what: &str| format!("The filter for {:?} needs a {what}", filter.column);
    let compare = |order: std::cmp::Ordering| match filter.op {
        Op::Is => order.is_eq(),
        Op::Not => order.is_ne(),
        Op::Min => order.is_ge(),
        Op::Max | Op::Has => order.is_le(),
    };
    Ok(match cells {
        Cells::Numbers(numbers) => {
            let wanted: f64 = filter.value.trim().replace(',', ".").parse().map_err(|_| wrong("number like 12.50"))?;
            numbers[row].map_or(filter.op == Op::Not, |n| compare(n.total_cmp(&wanted)))
        }
        Cells::Dates(dates) => {
            let wanted = Date::parse(&filter.value).ok_or_else(|| wrong("date like 2026-12-22"))?;
            dates[row].map_or(filter.op == Op::Not, |d| compare(d.cmp(&wanted)))
        }
        Cells::Text(texts) => {
            let (text, wanted) = (texts[row].to_lowercase(), filter.value.trim().to_lowercase());
            match filter.op {
                Op::Is => text == wanted,
                Op::Not => text != wanted,
                Op::Has => text.contains(&wanted),
                Op::Min => text >= wanted,
                Op::Max => text <= wanted,
            }
        }
    })
}

/// The first day of the period that a day is in.
fn period(day: Date, step: Step) -> Date {
    let (year, month, _) = day.parts();
    match step {
        Step::Auto | Step::Day => day,
        Step::Week => day.minus_days(day.weekday() as u32),
        Step::Month => day.month_start(),
        Step::Quarter => Date::parse(&format!("{year:04}-{:02}-01", (month - 1) / 3 * 3 + 1)).unwrap_or(day),
        Step::Year => Date::parse(&format!("{year:04}-01-01")).unwrap_or(day),
    }
}

fn next(start: Date, step: Step) -> Date {
    let days = match step { Step::Auto | Step::Day => 1, Step::Week => 7, Step::Month => 31, Step::Quarter => 92, Step::Year => 366 };
    period(start.plus_days(days), step)
}

fn period_names(start: Date, step: Step) -> (String, String) {
    let (year, month, day) = start.parts();
    let name = MONTHS[month - 1];
    match step {
        Step::Auto | Step::Day => (start.to_string(), format!("{day} {name}")),
        Step::Week => (format!("Week of {start}"), format!("{day} {name}")),
        Step::Month => (format!("{name} {year}"), format!("{name} {year}")),
        Step::Quarter => (format!("Q{} {year}", (month - 1) / 3 + 1), format!("Q{} {year}", (month - 1) / 3 + 1)),
        Step::Year => (year.to_string(), year.to_string()),
    }
}

fn choose_step(first: Date, last: Date) -> Step {
    match last.days_after(first) {
        ..=31 => Step::Day,
        32..=182 => Step::Week,
        183..=1100 => Step::Month,
        1101..=3700 => Step::Quarter,
        _ => Step::Year,
    }
}

/// The date column that a range of days is about.
pub fn time_column<'a>(data: &'a Data, spec: &'a Spec) -> Option<&'a str> {
    let is_date = |name: &&str| matches!(data.column(name), Some(Cells::Dates(_)));
    Some(spec.by.as_str()).filter(is_date).or_else(|| data.names.iter().map(String::as_str).find(is_date))
}

pub fn first_day(data: &Data, spec: &Spec) -> Option<Date> {
    match data.column(time_column(data, spec)?) { Some(Cells::Dates(dates)) => dates.iter().flatten().min().copied(), _ => None }
}

fn name_at(cells: &Cells, row: usize) -> String {
    let name = match cells {
        Cells::Text(texts) => texts[row].clone(),
        Cells::Numbers(numbers) => numbers[row].map_or_else(String::new, |n| n.to_string()),
        Cells::Dates(dates) => dates[row].map_or_else(String::new, |d| d.to_string()),
    };
    if name.is_empty() { "(empty)".into() } else { name }
}

/// `days` keeps only rows from these days, first and last included.
pub fn run(data: &Data, spec: &Spec, days: Option<(Date, Date)>, today: Date) -> Result<Answer, String> {
    let column = |name: &str| data.column(name).ok_or_else(|| format!("The data has no column {name:?} any more"));
    let what = if spec.how == How::Count { None } else if spec.what.is_empty() { return Err("Choose the column to calculate with".into()) } else { Some(column(&spec.what)?) };
    if let (Some(cells), true) = (what, spec.how != How::Different) {
        if !matches!(cells, Cells::Numbers(_)) { return Err(format!("{:?} has no numbers. Choose another column, or change its type in the data", spec.what)); }
    }
    let is_single = spec.shape == Shape::Number;
    let by = if is_single { None } else if spec.by.is_empty() { return Err("Choose a column for \"for each\"".into()) } else { Some(column(&spec.by)?) };
    let split = if is_single || spec.split.is_empty() || spec.split == spec.by { None } else { Some(column(&spec.split)?) };
    let is_time = matches!(by, Some(Cells::Dates(_)));
    if spec.shape == Shape::Lines && !is_time { return Err("Lines need a date column for \"for each\". Choose bars instead".into()); }
    let adds_up = matches!(spec.how, How::Count | How::Sum);
    if spec.shape == Shape::Bars && split.is_some() && !adds_up { return Err("Only counts and totals can be stacked. Choose lines or a table".into()); }

    let mut rows: Vec<usize> = (0..data.rows).collect();
    for filter in spec.filters.iter().filter(|f| !f.column.is_empty()) {
        let cells = column(&filter.column)?;
        let mut kept = Vec::with_capacity(rows.len());
        for row in rows { if passes(cells, row, filter)? { kept.push(row); } }
        rows = kept;
    }

    let value = |row: usize| match what { Some(Cells::Numbers(n)) => n[row], _ => None };
    let add = |sum: &mut Sum, row: usize| {
        sum.add(value(row));
        if spec.how != How::Different { return }
        match what {
            Some(Cells::Text(t)) if !t[row].is_empty() => { sum.seen.insert(hash(&t[row])); }
            Some(Cells::Numbers(n)) => sum.seen.extend(n[row].map(|n| hash(n.to_bits()))),
            Some(Cells::Dates(d)) => sum.seen.extend(d[row].map(|d| hash(d.iso()))),
            _ => {}
        }
    };

    // The series are chosen before the range of days, so each one keeps its place and colour.
    let mut series: Vec<String> = Vec::new();
    let mut place: HashMap<String, usize> = HashMap::new();
    if let Some(split) = split {
        let mut sizes: HashMap<String, f64> = HashMap::new();
        for &row in &rows { *sizes.entry(name_at(split, row)).or_default() += if spec.how == How::Sum { value(row).unwrap_or(0.0).abs() } else { 1.0 }; }
        let mut sizes: Vec<_> = sizes.into_iter().collect();
        sizes.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        let own = if sizes.len() > MOST_SERIES { MOST_SERIES - 1 } else { sizes.len() };
        for (i, (name, _)) in sizes.iter().enumerate() { place.insert(name.clone(), i.min(own)); }
        series = sizes.iter().take(own).map(|s| s.0.clone()).collect();
        if sizes.len() > own { series.push(OTHER.into()); }
    }
    let width = series.len().max(1);
    let series_of = |row: usize| split.map_or(0, |s| place.get(&name_at(s, row)).copied().unwrap_or(0));

    if let Some((first, last)) = days {
        if let Some(Cells::Dates(dates)) = time_column(data, spec).and_then(|name| data.column(name)) {
            rows.retain(|row| dates[*row].is_some_and(|d| d >= first && d <= last));
        }
    }
    let unit = if matches!(spec.how, How::Count | How::Different) { String::new() } else { data.unit(&spec.what) };
    let values = |sums: &[Sum]| sums.iter().map(|s| if s.rows == 0 && !adds_up { None } else { s.value(spec.how) }).collect::<Vec<_>>();
    let mut out: Vec<Row> = Vec::new();

    match by {
        None => {
            let mut sum = Sum::default();
            for row in rows { add(&mut sum, row); }
            out.push(Row { label: String::new(), short: String::new(), values: vec![sum.value(spec.how)], part: false });
        }
        Some(Cells::Dates(dates)) => {
            let known: Vec<(Date, usize)> = rows.into_iter().filter_map(|row| Some((dates[row]?, row))).collect();
            let (Some(first), Some(last)) = (known.iter().map(|k| k.0).min(), known.iter().map(|k| k.0).max()) else {
                return Ok(Answer { rows: out, series, unit, is_time, adds_up });
            };
            let step = if spec.step == Step::Auto { choose_step(first, last) } else { spec.step };
            let mut periods: BTreeMap<Date, Vec<Sum>> = BTreeMap::new();
            // Periods without rows are shown too, or a quiet month would go unnoticed.
            let mut start = period(first, step);
            while start <= last {
                periods.insert(start, vec![Sum::default(); width]);
                if periods.len() > MOST_POINTS { return Err("That is too many points for one chart. Choose a longer step, or add a filter".into()); }
                start = next(start, step);
            }
            for (day, row) in known {
                if let Some(sums) = periods.get_mut(&period(day, step)) { add(&mut sums[series_of(row)], row); }
            }
            for (start, sums) in periods {
                let (mut label, short) = period_names(start, step);
                let end = next(start, step);
                let (is_open, is_cut) = (start <= today && end > today, days.is_some_and(|(first, last)| start < first || last.days_after(end) < -1));
                let part = step != Step::Day && (is_open || is_cut);
                if part { label += if is_open { ", so far" } else { ", in part" }; }
                out.push(Row { label, short, values: values(&sums), part });
            }
        }
        Some(cells) => {
            let mut groups: HashMap<String, Vec<Sum>> = HashMap::new();
            for row in rows { add(&mut groups.entry(name_at(cells, row)).or_insert_with(|| vec![Sum::default(); width])[series_of(row)], row); }
            let whole = |sums: &[Sum]| sums.iter().cloned().reduce(|mut a, b| { a.merge(b); a }).and_then(|s| s.value(spec.how));
            let mut groups: Vec<(String, Option<f64>, Vec<Sum>)> = groups.into_iter().map(|(name, sums)| { let size = whole(&sums); (name, size, sums) }).collect();
            groups.sort_by(|a, b| b.1.unwrap_or(f64::MIN).total_cmp(&a.1.unwrap_or(f64::MIN)).then_with(|| a.0.cmp(&b.0)));
            let most = match (spec.shape, spec.most) { (Shape::List, 0) => MOST_POINTS, (_, 0) => 10, (_, n) => n.min(MOST_POINTS) };
            // One left over is shown itself instead of "Other".
            let rest = if groups.len() > most + 1 { groups.split_off(most) } else { vec![] };
            let count = rest.len();
            out = groups.into_iter().map(|(name, _, sums)| Row { short: name.clone(), label: name, values: values(&sums), part: false }).collect();
            let rest = rest.into_iter().map(|g| g.2).reduce(|mut a, b| { a.iter_mut().zip(b).for_each(|(a, b)| a.merge(b)); a });
            if let Some(sums) = rest { out.push(Row { label: format!("{OTHER} ({count} more)"), short: OTHER.into(), values: values(&sums), part: false }); }
        }
    }
    Ok(Answer { rows: out, series, unit, is_time, adds_up })
}

/// "Day" and "Amount" columns that make good first charts.
pub fn suggest(data: &Data) -> Vec<(String, Spec)> {
    let is_number = |name: &&String| matches!(data.column(name), Some(Cells::Numbers(_)));
    let counts_something = |name: &&String| {
        let words: Vec<String> = name.to_lowercase().split(|c: char| !c.is_alphanumeric()).map(str::to_owned).collect();
        !words.iter().any(|w| ["id", "no", "nr", "number", "year", "month", "zip", "code", "postcode", "row"].contains(&w.as_str()))
    };
    let is_money = |name: &&String| ["amount", "total", "revenue", "sales", "price", "sum", "value", "cost", "umsatz", "betrag", "turnover"].iter().any(|w| name.to_lowercase().contains(w));
    let numbers: Vec<&String> = data.names.iter().filter(is_number).filter(counts_something).collect();
    let amount = numbers.iter().find(|n| !matches!(data.unit(n).as_str(), "" | "%")).or_else(|| numbers.iter().find(|n| is_money(n))).or(numbers.first()).map(|n| (*n).clone());
    let percent = amount.as_ref().is_some_and(|a| data.unit(a) == "%");
    let how = match amount { None => How::Count, Some(_) if percent => How::Average, Some(_) => How::Sum };
    let what = amount.unwrap_or_default();
    let title = if how == How::Count { "Entries".to_owned() } else { what.clone() };
    let base = Spec { how, what, ..Spec::default() };
    let mut charts = Vec::new();
    if how != How::Count { charts.push((format!("{title}, {}", if percent { "average" } else { "total" }), Spec { shape: Shape::Number, ..base.clone() })); }
    charts.push(("Number of entries".to_owned(), Spec { shape: Shape::Number, how: How::Count, ..Spec::default() }));
    if let Some(day) = data.names.iter().find(|n| matches!(data.column(n), Some(Cells::Dates(_)))) {
        charts.push((format!("{title} over time"), Spec { shape: Shape::Lines, by: day.clone(), ..base.clone() }));
    }
    let groups = data.names.iter().filter(|name| match data.column(name) {
        Some(Cells::Text(texts)) => {
            let different = texts.iter().filter(|t| !t.is_empty()).collect::<HashSet<_>>().len();
            (2..=60).contains(&different) && different * 2 <= data.rows
        }
        _ => false,
    });
    // Two in a row, so none stands alone when there are more.
    let mut groups: Vec<&String> = groups.take(4).collect();
    if groups.len() == 3 { groups.pop(); }
    charts.extend(groups.into_iter().map(|name| (format!("{title} by {name}"), Spec { by: name.clone(), ..base.clone() })));
    charts
}
