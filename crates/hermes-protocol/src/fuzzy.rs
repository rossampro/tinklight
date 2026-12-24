#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FuzzyMatch {
    pub score: i32,
    pub positions: Vec<usize>,
}

/// Simple deterministic fuzzy score: higher is better, `None` means no subsequence match.
pub fn fuzzy_score(query: &str, candidate: &str) -> Option<FuzzyMatch> {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return Some(FuzzyMatch {
            score: 0,
            positions: Vec::new(),
        });
    }
    let q_chars: Vec<char> = q.chars().collect();
    let c_chars: Vec<char> = candidate.chars().collect();
    let mut qi = 0;
    let mut score = 0i32;
    let mut prev_match: Option<usize> = None;
    let mut positions = Vec::with_capacity(q_chars.len());

    for (ci, ch) in c_chars.iter().enumerate() {
        let lower = ch.to_ascii_lowercase();
        if qi < q_chars.len() && lower == q_chars[qi] {
            score += 10;
            if ci == 0 {
                score += 15;
            } else {
                let prev = c_chars[ci - 1];
                if matches!(prev, ' ' | '/' | '-' | '_' | '.' | ':') {
                    score += 12;
                }
            }
            if prev_match == Some(ci.saturating_sub(1)) {
                score += 8;
            }
            positions.push(ci);
            prev_match = Some(ci);
            qi += 1;
        } else {
            score -= 1;
        }
    }

    if qi == q_chars.len() {
        Some(FuzzyMatch { score, positions })
    } else {
        None
    }
}

pub fn fuzzy_rank<T>(query: &str, items: &[T], text_of: impl Fn(&T) -> &str) -> Vec<(usize, FuzzyMatch)> {
    let mut ranked: Vec<(usize, FuzzyMatch)> = items
        .iter()
        .enumerate()
        .filter_map(|(idx, item)| fuzzy_score(query, text_of(item)).map(|m| (idx, m)))
        .collect();
    ranked.sort_by(|a, b| b.1.score.cmp(&a.1.score).then_with(|| a.0.cmp(&b.0)));
    ranked
}
