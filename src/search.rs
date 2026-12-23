// SPDX-License-Identifier: AGPL-3.0-only

use std::cmp::Ordering;

use rustc_hash::FxHashMap;

use crate::tokenize::{normalize, tokens};
use crate::{Error, Index};

const K1: f32 = 1.2;
const B: f32 = 0.75;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Term {
    pub text: String,
    pub prefix: bool,
}

#[derive(Debug, Clone)]
pub struct Query {
    pub(crate) terms: Vec<Term>,
}

#[derive(Debug, Clone, Copy)]
pub struct Hit {
    pub document: u32,
    pub score: f32,
}

#[derive(Debug)]
pub struct Results {
    pub hits: Vec<Hit>,
    pub total: usize,
}

impl Query {
    pub fn parse(input: &str) -> Result<Self, Error> {
        let mut terms: Vec<Term> = Vec::new();
        for word in input.split_whitespace() {
            add_word(word, &mut terms);
        }
        if terms.is_empty() {
            return Err(Error::EmptyQuery);
        }
        Ok(Self { terms })
    }
}

fn add_word(word: &str, terms: &mut Vec<Term>) {
    let mut parts = tokens(word).peekable();
    while let Some(part) = parts.next() {
        let mut text = String::new();
        normalize(part, &mut text);
        let prefix = parts.peek().is_none() && word.ends_with('*');
        let term = Term { text, prefix };
        if !terms.contains(&term) {
            terms.push(term);
        }
    }
}

fn term_postings(index: &Index, term: &Term) -> Result<Vec<(u32, u32)>, Error> {
    let matching = index.matching_terms(&term.text, term.prefix)?;
    if matching.len() == 1 {
        return index.postings(matching.start);
    }
    let mut merged: FxHashMap<u32, u32> = FxHashMap::default();
    for position in matching {
        for (document, frequency) in index.postings(position)? {
            let total = merged.entry(document).or_default();
            *total = total.saturating_add(frequency);
        }
    }
    let mut list: Vec<(u32, u32)> = merged.into_iter().collect();
    list.sort_unstable();
    Ok(list)
}

fn inverse_document_frequency(documents: u32, matching: usize) -> f32 {
    let documents = documents as f32;
    let matching = matching as f32;
    (1.0 + (documents - matching + 0.5) / (matching + 0.5)).ln()
}

fn best_first(a: &Hit, b: &Hit) -> Ordering {
    b.score
        .total_cmp(&a.score)
        .then(a.document.cmp(&b.document))
}

pub fn search(index: &Index, query: &Query, limit: usize) -> Result<Results, Error> {
    let mut lists = Vec::with_capacity(query.terms.len());
    for term in &query.terms {
        lists.push(term_postings(index, term)?);
    }
    lists.sort_unstable_by_key(Vec::len);

    let Some((shortest, others)) = lists.split_first() else {
        return Err(Error::EmptyQuery);
    };
    let weights: Vec<f32> = lists
        .iter()
        .map(|list| inverse_document_frequency(index.document_count(), list.len()))
        .collect();
    let average = index.average_tokens();
    let mut cursors = vec![0; others.len()];
    let mut hits = Vec::new();

    'candidates: for &(document, frequency) in shortest {
        let length = index.document(document)?.tokens as f32;
        let norm = K1 * (1.0 - B + B * length / average);
        let mut score = weight(weights[0], frequency, norm);
        for (number, list) in others.iter().enumerate() {
            let rest = &list[cursors[number]..];
            match rest.binary_search_by_key(&document, |posting| posting.0) {
                Ok(found) => {
                    cursors[number] += found;
                    score += weight(weights[number + 1], rest[found].1, norm);
                }
                Err(next) => {
                    cursors[number] += next;
                    continue 'candidates;
                }
            }
        }
        hits.push(Hit { document, score });
    }

    let total = hits.len();
    if limit < hits.len() {
        hits.select_nth_unstable_by(limit, best_first);
        hits.truncate(limit);
    }
    hits.sort_unstable_by(best_first);
    Ok(Results { hits, total })
}

fn weight(inverse_frequency: f32, frequency: u32, norm: f32) -> f32 {
    let frequency = frequency as f32;
    inverse_frequency * frequency * (K1 + 1.0) / (frequency + norm)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn term(text: &str, prefix: bool) -> Term {
        Term {
            text: text.to_owned(),
            prefix,
        }
    }

    #[test]
    fn parses_prefix_on_the_last_part_of_a_word() {
        let query = Query::parse("Read_fi* now now").unwrap();
        assert_eq!(
            query.terms,
            [term("read", false), term("fi", true), term("now", false)]
        );
    }

    #[test]
    fn rejects_a_query_without_terms() {
        assert!(matches!(Query::parse("* --"), Err(Error::EmptyQuery)));
    }
}
