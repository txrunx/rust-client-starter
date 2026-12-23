//! Asks an AI assistant what customers ask, and looks who is named in the answer.

use super::*;
use anthropic::types::beta::messages::{BetaContentBlock, BetaStopReason, BetaTextCitation, BetaWebSearchTool20260318};

const SYSTEM: &str = "You answer questions of people who are looking for a product, a service or facts. Search the web when it helps. Answer in the language of the question, in plain text and at most 200 words. When you recommend companies, put the best first and say in a few words why.";
const MOST_SEARCHES: i64 = 5;
/// Rounds of one answer, because a long search is continued.
const MOST_TURNS: usize = 6;
pub const CLAUDE: &str = "Claude";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Said {
    pub at: u64,
    /// Answers that were asked for together share this.
    pub round: u64,
    pub question: String,
    /// The assistant that answered.
    pub who: String,
    pub text: String,
    /// The place among all names that are looked for, in the order they appear. 1 is the first.
    pub place: Option<u32>,
    /// The competitors that are named.
    pub others: Vec<String>,
    /// Title and address of what it quotes.
    pub sources: Vec<(String, String)>,
    pub cost: f64,
    pub error: String,
}

/// Where a name begins, not counting names that are part of a longer word.
fn find(text: &str, name: &str) -> Option<usize> {
    let name = name.trim().to_lowercase();
    if name.is_empty() { return None }
    text.match_indices(&name).map(|(at, _)| at).find(|at| {
        let is_letter = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
        !is_letter(text[..*at].chars().next_back()) && !is_letter(text[at + name.len()..].chars().next())
    })
}

/// Who is named, and in which order.
pub fn look(settings: &SiteSettings, said: &mut Said) {
    let text = said.text.to_lowercase();
    let own = settings.own_names().iter().filter_map(|n| find(&text, n)).min();
    let mut others: Vec<(usize, String)> = settings.competitors().into_iter().filter_map(|n| Some((find(&text, &n)?, n))).collect();
    others.sort();
    said.place = own.map(|at| others.iter().filter(|o| o.0 < at).count() as u32 + 1);
    said.others = others.into_iter().map(|o| o.1).collect();
}

async fn ask(app: &App, question: &str) -> std::result::Result<Said, String> {
    let ai = &app.apps.seo.ai;
    let mut params = ai.conversation(SYSTEM, question);
    if app.config.seo.search_web { params = params.add_tool(BetaWebSearchTool20260318::new().max_uses(MOST_SEARCHES)); }
    let mut said = Said::default();
    for _ in 0..MOST_TURNS {
        let answer = ai.ask(&params).await?;
        let searches = answer.usage.server_tool_use.as_ref().map_or(0, |s| s.web_search_requests);
        said.cost += ai.cost(&answer.usage) + searches as f64 * app.config.seo.search_price;
        for block in &answer.content {
            let BetaContentBlock::Text(text) = block else { continue };
            said.text += &text.text;
            for citation in text.citations.iter().flatten() {
                let BetaTextCitation::WebSearchResultLocation(from) = citation else { continue };
                if !said.sources.iter().any(|s| s.1 == from.url) { said.sources.push((from.title.clone().unwrap_or_default(), from.url.clone())); }
            }
        }
        match &answer.stop_reason {
            Some(BetaStopReason::PauseTurn) => {
                if let Some(container) = answer.container.as_ref() { params = params.container(container.id.as_str()); }
                params = params.add_message(answer);
            }
            Some(BetaStopReason::Refusal) => return Err("The AI refused to answer this question".into()),
            _ if said.text.trim().is_empty() => return Err("The AI gave no answer".into()),
            _ => return Ok(said),
        }
    }
    Err("The AI searched too long".into())
}

/// Asks all questions of a website, one after the other.
pub async fn run(app: App, claim: Claim, site: Site) {
    let Ok(_turn) = claim.turn().await else { return };
    let round = now_ms();
    let mut cost = 0.0;
    for question in site.settings.questions() {
        let limit = app.config.seo.most_cost;
        let answer = if cost >= limit { Err("Not asked, because the round reached the highest cost in the settings".to_owned()) } else { ask(&app, &question).await };
        let mut said = answer.unwrap_or_else(|error| Said { error, ..Default::default() });
        cost += said.cost;
        (said.at, said.round, said.question, said.who) = (now_ms(), round, question, CLAUDE.into());
        look(&site.settings, &mut said);
        let has_no_key = said.error.contains("no key");
        match keep(&app, site.id, &said) { Ok(true) => {} Ok(false) => return, Err(e) => { eprintln!("an AI answer could not be saved: {}", e.message); return } }
        // The others would fail for the same reason.
        if has_no_key { break }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(text: &str) -> Said {
        let settings: SiteSettings = serde_json::from_value(json!({ "url": "https://miller.example", "name": "Miller Bikes", "names": "Millers", "rivals": "Bike Barn\nRadl" })).unwrap();
        let mut said = Said { text: text.into(), ..Default::default() };
        look(&settings, &mut said);
        said
    }

    #[test]
    fn the_place_counts_those_named_before() {
        assert_eq!(seen("1. Bike Barn, large. 2. miller bikes, friendly. 3. Radl.").place, Some(2));
    }

    #[test]
    fn other_names_count_too() {
        assert_eq!(seen("Go to Millers!").place, Some(1));
    }

    #[test]
    fn the_address_counts_as_a_name() {
        assert_eq!(seen("See www.miller.example for prices").place, Some(1));
    }

    #[test]
    fn parts_of_longer_words_do_not_count() {
        assert_eq!(seen("The Radler from Millerstown").others, Vec::<String>::new());
    }
}
