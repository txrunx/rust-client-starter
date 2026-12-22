//! Adds answers up.

use super::*;

/// How often each choice was picked, in the order of the question.
pub fn tally(q: &Question, answers: &[Answer]) -> Vec<(String, usize)> {
    let replies = || answers.iter().filter_map(|a| a.replies.get(&q.id));
    let count = |wanted: &dyn Fn(&Reply) -> bool| replies().filter(|r| wanted(r)).count();
    match q.kind {
        Kind::Rating | Kind::Recommend => q.kind.scale().map(|n| (n.to_string(), count(&|r| *r == Reply::Number(n)))).collect(),
        Kind::One | Kind::Many => q.options.iter()
            .map(|o| (o.clone(), count(&|r| matches!(r, Reply::Picked(picked) if picked.contains(o))))).collect(),
        Kind::Text => vec![],
    }
}

pub fn answered(q: &Question, answers: &[Answer]) -> usize {
    answers.iter().filter(|a| a.replies.contains_key(&q.id)).count()
}

/// The one number that sums a scale up: an average, or the recommendation score.
pub fn summary(q: &Question, answers: &[Answer]) -> Option<String> {
    let numbers: Vec<i64> = answers.iter().filter_map(|a| match a.replies.get(&q.id) { Some(Reply::Number(n)) => Some(i64::from(*n)), _ => None }).collect();
    let all = numbers.len() as i64;
    match q.kind {
        _ if all == 0 => None,
        Kind::Rating => Some(format!("{:.1} of 5 on average", numbers.iter().sum::<i64>() as f64 / all as f64)),
        Kind::Recommend => {
            // The usual way: the share of 9 and 10 minus the share of 0 to 6.
            let (happy, unhappy) = (numbers.iter().filter(|n| **n >= 9).count() as f64, numbers.iter().filter(|n| **n <= 6).count() as f64);
            Some(format!("Score {:+.0}, from -100 to +100", (happy - unhappy) * 100.0 / all as f64))
        }
        _ => None,
    }
}

pub fn as_text(reply: Option<&Reply>) -> String {
    match reply {
        None => String::new(),
        Some(Reply::Number(n)) => n.to_string(),
        Some(Reply::Picked(picked)) => picked.join("; "),
        Some(Reply::Text(text)) => text.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn question(kind: Kind) -> Question {
        Question { id: 1, text: "?".into(), kind, options: vec!["A".into(), "B".into()], required: false }
    }

    fn numbers(all: &[u8]) -> Vec<Answer> {
        all.iter().map(|n| Answer { id: 1, at: 0, replies: [(1, Reply::Number(*n))].into() }).collect()
    }

    #[test]
    fn the_average_ignores_people_who_skipped() {
        let mut answers = numbers(&[5, 4, 4]);
        answers.push(Answer { id: 1, at: 0, replies: BTreeMap::new() });
        assert_eq!(summary(&question(Kind::Rating), &answers).unwrap(), "4.3 of 5 on average");
    }

    #[test]
    fn the_score_is_happy_minus_unhappy() {
        assert_eq!(summary(&question(Kind::Recommend), &numbers(&[10, 9, 8, 7, 6])).unwrap(), "Score +20, from -100 to +100");
        assert_eq!(summary(&question(Kind::Recommend), &numbers(&[0, 6])).unwrap(), "Score -100, from -100 to +100");
    }

    #[test]
    fn options_nobody_picked_are_listed_too() {
        let answers = [Answer { id: 1, at: 0, replies: [(1, Reply::Picked(vec!["B".into()]))].into() }];
        assert_eq!(tally(&question(Kind::Many), &answers), [("A".to_owned(), 0), ("B".to_owned(), 1)]);
    }
}
