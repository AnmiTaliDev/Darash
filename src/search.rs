// SPDX-License-Identifier: AGPL-3.0-only

use std::cmp::Ordering;
use std::ops::Range;

use rustc_hash::FxHashMap;

use crate::index::{Part, Posting, Segment, take_positions};
use crate::tokenize::{normalize, tokens};
use crate::{Error, Index};

const K1: f32 = 1.2;
const B: f32 = 0.75;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Term {
    pub text: String,
    pub prefix: bool,
}

impl Term {
    pub fn matches(&self, normalized: &str) -> bool {
        if self.prefix {
            normalized.starts_with(&self.text)
        } else {
            normalized == self.text
        }
    }
}

#[derive(Debug, Clone)]
pub struct Query {
    pub(crate) terms: Vec<Term>,
    pub(crate) phrases: Vec<Vec<usize>>,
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
        let mut query = Self {
            terms: Vec::new(),
            phrases: Vec::new(),
        };
        for (number, part) in input.split('"').enumerate() {
            if number % 2 == 1 {
                query.add_phrase(part);
                continue;
            }
            for word in part.split_whitespace() {
                for term in word_terms(word) {
                    query.add_term(term);
                }
            }
        }
        if query.terms.is_empty() {
            return Err(Error::EmptyQuery);
        }
        Ok(query)
    }

    fn add_term(&mut self, term: Term) -> usize {
        match self.terms.iter().position(|known| *known == term) {
            Some(found) => found,
            None => {
                self.terms.push(term);
                self.terms.len() - 1
            }
        }
    }

    fn add_phrase(&mut self, text: &str) {
        let mut phrase = Vec::new();
        for word in text.split_whitespace() {
            for term in word_terms(word) {
                phrase.push(self.add_term(term));
            }
        }
        if phrase.len() > 1 {
            self.phrases.push(phrase);
        }
    }
}

fn word_terms(word: &str) -> Vec<Term> {
    let mut terms = Vec::new();
    let mut parts = tokens(word).peekable();
    while let Some(part) = parts.next() {
        let mut text = String::new();
        normalize(part, &mut text);
        let prefix = parts.peek().is_none() && word.ends_with('*');
        terms.push(Term { text, prefix });
    }
    terms
}

fn term_postings(part: &Part, term: &Term) -> Result<Vec<Posting>, Error> {
    let segment = &part.segment;
    let matching = segment.matching_terms(&term.text, term.prefix)?;
    let mut list = if matching.len() == 1 {
        segment.postings(matching.start)?
    } else {
        merged_postings(segment, matching)?
    };
    list.retain(|posting| part.is_live(posting.document));
    Ok(list)
}

fn merged_postings(segment: &Segment, matching: Range<usize>) -> Result<Vec<Posting>, Error> {
    let mut merged: FxHashMap<u32, u32> = FxHashMap::default();
    for term in matching {
        for posting in segment.postings(term)? {
            let total = merged.entry(posting.document).or_default();
            *total = total.saturating_add(posting.frequency);
        }
    }
    let mut list: Vec<Posting> = merged
        .into_iter()
        .map(|(document, frequency)| Posting {
            document,
            frequency,
        })
        .collect();
    list.sort_unstable_by_key(document_of);
    Ok(list)
}

fn document_of(posting: &Posting) -> u32 {
    posting.document
}

fn term_positions(
    segment: &Segment,
    term: &Term,
    candidates: &[Hit],
) -> Result<FxHashMap<u32, Vec<u32>>, Error> {
    let mut found: FxHashMap<u32, Vec<u32>> = FxHashMap::default();
    for hit in candidates {
        found.insert(hit.document, Vec::new());
    }
    for number in segment.matching_terms(&term.text, term.prefix)? {
        let mut bytes = segment.positions(number)?;
        for posting in segment.postings(number)? {
            let positions = take_positions(&mut bytes, posting.frequency)?;
            if let Some(all) = found.get_mut(&posting.document) {
                all.extend(positions);
            }
        }
    }
    for positions in found.values_mut() {
        positions.sort_unstable();
    }
    Ok(found)
}

fn keep_phrase(
    segment: &Segment,
    query: &Query,
    phrase: &[usize],
    hits: &mut Vec<Hit>,
) -> Result<(), Error> {
    let mut positions = Vec::with_capacity(phrase.len());
    for &term in phrase {
        positions.push(term_positions(segment, &query.terms[term], hits)?);
    }
    hits.retain(|hit| is_adjacent(&positions, hit.document));
    Ok(())
}

fn is_adjacent(positions: &[FxHashMap<u32, Vec<u32>>], document: u32) -> bool {
    let Some((first, rest)) = positions.split_first() else {
        return false;
    };
    first[&document].iter().any(|&start| {
        rest.iter().enumerate().all(|(offset, term)| {
            term[&document]
                .binary_search(&start.saturating_add(offset as u32 + 1))
                .is_ok()
        })
    })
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
    let mut lists = Vec::with_capacity(index.parts().len());
    let mut frequencies = vec![0; query.terms.len()];
    for part in index.parts() {
        let mut found = Vec::with_capacity(query.terms.len());
        for (term, frequency) in query.terms.iter().zip(&mut frequencies) {
            let list = term_postings(part, term)?;
            *frequency += list.len();
            found.push(list);
        }
        lists.push(found);
    }
    let documents = index.document_count();
    let weights: Vec<f32> = frequencies
        .iter()
        .map(|&matching| inverse_document_frequency(documents, matching))
        .collect();
    let average = index.average_tokens();

    let mut hits = Vec::new();
    for (part, found) in index.parts().iter().zip(&lists) {
        let mut matches = intersect(part, found, &weights, average)?;
        for phrase in &query.phrases {
            keep_phrase(&part.segment, query, phrase, &mut matches)?;
        }
        hits.extend(matches.into_iter().map(|hit| Hit {
            document: part.base + hit.document,
            ..hit
        }));
    }

    let total = hits.len();
    if limit < hits.len() {
        hits.select_nth_unstable_by(limit, best_first);
        hits.truncate(limit);
    }
    hits.sort_unstable_by(best_first);
    Ok(Results { hits, total })
}

fn intersect(
    part: &Part,
    lists: &[Vec<Posting>],
    weights: &[f32],
    average: f32,
) -> Result<Vec<Hit>, Error> {
    let mut order: Vec<usize> = (0..lists.len()).collect();
    order.sort_unstable_by_key(|&term| lists[term].len());
    let Some((&shortest, others)) = order.split_first() else {
        return Ok(Vec::new());
    };
    let mut cursors = vec![0; others.len()];
    let mut hits = Vec::new();

    'candidates: for &Posting {
        document,
        frequency,
    } in &lists[shortest]
    {
        let length = part.segment.document(document)?.tokens as f32;
        let norm = K1 * (1.0 - B + B * length / average);
        let mut score = weight(weights[shortest], frequency, norm);
        for (&term, cursor) in others.iter().zip(&mut cursors) {
            let rest = &lists[term][*cursor..];
            match rest.binary_search_by_key(&document, document_of) {
                Ok(found) => {
                    *cursor += found;
                    score += weight(weights[term], rest[found].frequency, norm);
                }
                Err(next) => {
                    *cursor += next;
                    continue 'candidates;
                }
            }
        }
        hits.push(Hit { document, score });
    }
    Ok(hits)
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
    fn parses_quoted_phrases() {
        let query = Query::parse("full \"disk is full\"").unwrap();
        assert_eq!(query.terms.len(), 3);
        assert_eq!(query.phrases, [[1, 2, 0]]);
    }

    #[test]
    fn rejects_a_query_without_terms() {
        assert!(matches!(Query::parse("* -- \"\""), Err(Error::EmptyQuery)));
    }
}
