use std::{
    cmp::Reverse,
    collections::{HashMap, HashSet},
};

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;

use crate::embed::similarity;

const LEAST_SIMILAR: f32 = 0.63;
const WEAKEST_WORDS: f64 = 0.3;
const WORD_HITS: usize = 400;
const RANK_OFFSET: f64 = 60.0;
const RESULTS: usize = 60;
const PASSAGES: usize = 3;
const EXCERPT: usize = 240;
const STEM: usize = 5;

pub const COMMON_WORDS: [&str; 59] = [
    "a", "an", "and", "are", "as", "at", "be", "but", "by", "do", "does", "for", "from", "had",
    "has", "have", "how", "i", "if", "in", "into", "is", "it", "its", "of", "on", "or", "our",
    "so", "than", "that", "the", "their", "then", "there", "these", "they", "this", "to", "was",
    "we", "were", "what", "when", "where", "which", "who", "why", "will", "with", "you", "your",
    "my", "me", "about", "can", "find", "show", "not",
];

#[derive(Serialize)]
pub struct Hit {
    id: i64,
    kind: String,
    title: String,
    location: String,
    site: String,
    changed_at: i64,
    matched: &'static str,
    passages: Vec<HitPassage>,
}

#[derive(Serialize)]
struct HitPassage {
    id: i64,
    text: String,
    seconds: Option<f64>,
    preview: bool,
}

#[derive(Default)]
struct Candidate {
    score: f64,
    similarity: f32,
    by_words: bool,
    by_meaning: bool,
    passages: Vec<i64>,
}

pub fn search(
    connection: &Connection,
    query: &str,
    vector: Option<&[u8]>,
    kind: &str,
) -> Result<Vec<Hit>> {
    let words = query_words(query);
    let mut candidates: HashMap<i64, Candidate> = HashMap::new();
    for (rank, (item, passages)) in word_ranking(connection, &words, kind)?
        .into_iter()
        .enumerate()
    {
        let candidate = candidates.entry(item).or_default();
        candidate.score += 1.0 / (RANK_OFFSET + rank as f64);
        candidate.by_words = true;
        candidate.passages = passages;
    }
    if let Some(vector) = vector {
        for group in meaning_rankings(connection, vector, kind)? {
            for (rank, (item, similarity, passages)) in group.into_iter().enumerate() {
                let candidate = candidates.entry(item).or_default();
                candidate.score += 1.0 / (RANK_OFFSET + rank as f64);
                candidate.similarity = similarity;
                candidate.by_meaning = true;
                let by_words = std::mem::replace(&mut candidate.passages, passages);
                candidate.passages.extend(by_words);
            }
        }
        for (item, candidate) in std::mem::take(&mut candidates) {
            if candidate.by_meaning || says_enough(connection, &candidate.passages, &words)? {
                candidates.insert(item, candidate);
            }
        }
    }
    let mut ranked: Vec<(i64, Candidate)> = candidates.into_iter().collect();
    ranked.sort_by(|(left_id, left), (right_id, right)| {
        (right.score.total_cmp(&left.score))
            .then(right.similarity.total_cmp(&left.similarity))
            .then(right_id.cmp(left_id))
    });
    ranked.truncate(RESULTS);
    ranked
        .into_iter()
        .filter_map(|(item, candidate)| hit(connection, item, candidate, &words).transpose())
        .collect()
}

pub fn words(text: &str) -> impl Iterator<Item = String> {
    text.split(|letter: char| !letter.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
}

fn query_words(query: &str) -> Vec<String> {
    let all: Vec<String> = words(query).collect();
    let telling: Vec<String> = all
        .iter()
        .filter(|word| !COMMON_WORDS.contains(&word.as_str()))
        .cloned()
        .collect();
    if telling.is_empty() { all } else { telling }
}

fn word_ranking(
    connection: &Connection,
    words: &[String],
    kind: &str,
) -> Result<Vec<(i64, Vec<i64>)>> {
    let Some((last, first)) = words.split_last() else {
        return Ok(Vec::new());
    };
    let mut expression: String = first.iter().map(|word| format!("\"{word}\" OR ")).collect();
    expression.push_str(&format!("\"{last}\" OR \"{last}\"*"));
    let mut query = connection.prepare_cached(
        "SELECT p.id, p.item_id, bm25(words, 4.0, 1.0) AS score
         FROM words JOIN passages p ON p.id = words.rowid JOIN items i ON i.id = p.item_id
         WHERE words MATCH ?1 AND (?2 = '' OR i.kind = ?2) ORDER BY score LIMIT ?3",
    )?;
    let hits: Vec<(i64, i64, f64)> = query
        .query_map(params![expression, kind, WORD_HITS], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })?
        .collect::<Result<_, _>>()?;
    let best = hits.first().map_or(0.0, |hit| hit.2);
    let mut ranking: Vec<(i64, Vec<i64>)> = Vec::new();
    let mut places: HashMap<i64, usize> = HashMap::new();
    for (passage, item, _) in hits.into_iter().filter(|hit| hit.2 <= best * WEAKEST_WORDS) {
        let place = *places.entry(item).or_insert(ranking.len());
        if place == ranking.len() {
            ranking.push((item, Vec::new()));
        }
        ranking[place].1.push(passage);
    }
    Ok(ranking)
}

fn says_enough(connection: &Connection, passages: &[i64], words: &[String]) -> Result<bool> {
    if words.len() < 3 {
        return Ok(true);
    }
    let mut query = connection.prepare_cached(
        "SELECT i.title || ' ' || p.text FROM passages p JOIN items i ON i.id = p.item_id WHERE p.id = ?1",
    )?;
    let mut said = HashSet::new();
    for id in passages.iter().take(PASSAGES) {
        let text: Option<String> = query.query_row([id], |row| row.get(0)).optional()?;
        let text = text.unwrap_or_default().to_lowercase();
        said.extend(words.iter().filter(|word| {
            let stem: String = word.chars().take(STEM).collect();
            text.contains(&stem)
        }));
    }
    Ok(said.len() * 2 >= words.len())
}

type Meaning = (i64, f32, Vec<i64>);

fn meaning_rankings(
    connection: &Connection,
    vector: &[u8],
    kind: &str,
) -> Result<Vec<Vec<Meaning>>> {
    let mut found: [HashMap<i64, Vec<(f32, i64)>>; 3] = Default::default();
    let mut query =
        connection.prepare_cached("SELECT passage_id, item_id, kind, data FROM vectors")?;
    let mut rows = query.query([])?;
    while let Some(row) = rows.next()? {
        let row_kind = row.get_ref(2)?.as_str()?;
        if !kind.is_empty() && kind != row_kind {
            continue;
        }
        let similarity = similarity(vector, row.get_ref(3)?.as_blob()?);
        if similarity >= LEAST_SIMILAR {
            let group = match row_kind {
                "image" => 1,
                "video" => 2,
                _ => 0,
            };
            found[group]
                .entry(row.get(1)?)
                .or_default()
                .push((similarity, row.get(0)?));
        }
    }
    Ok(found.into_iter().map(best_first).collect())
}

fn best_first(group: HashMap<i64, Vec<(f32, i64)>>) -> Vec<Meaning> {
    let mut ranking: Vec<Meaning> = group
        .into_iter()
        .map(|(item, mut passages)| {
            passages.sort_by(|left, right| right.0.total_cmp(&left.0));
            (
                item,
                passages[0].0,
                passages.into_iter().map(|passage| passage.1).collect(),
            )
        })
        .collect();
    ranking.sort_by(|left, right| right.1.total_cmp(&left.1));
    ranking
}

fn hit(
    connection: &Connection,
    item: i64,
    candidate: Candidate,
    words: &[String],
) -> Result<Option<Hit>> {
    let mut passages: Vec<HitPassage> = Vec::new();
    let mut query = connection.prepare_cached(
        "SELECT id, text, seconds, EXISTS (SELECT 1 FROM previews WHERE passage_id = id) FROM passages WHERE id = ?1",
    )?;
    for id in candidate.passages {
        if passages.len() == PASSAGES {
            break;
        }
        if passages.iter().any(|passage| passage.id == id) {
            continue;
        }
        let passage = query.query_row([id], |row| {
            Ok(HitPassage {
                id: row.get(0)?,
                text: excerpt(row.get_ref(1)?.as_str()?, words),
                seconds: row.get(2)?,
                preview: row.get(3)?,
            })
        });
        passages.extend(passage.optional()?);
    }
    let matched = match (candidate.by_words, candidate.by_meaning) {
        (true, true) => "both",
        (true, false) => "words",
        _ => "meaning",
    };
    let mut query = connection.prepare_cached(
        "SELECT id, kind, title, location, site, changed_at FROM items WHERE id = ?1",
    )?;
    let hit = query.query_row([item], |row| {
        Ok(Hit {
            id: row.get(0)?,
            kind: row.get(1)?,
            title: row.get(2)?,
            location: row.get(3)?,
            site: row.get(4)?,
            changed_at: row.get(5)?,
            matched,
            passages,
        })
    });
    Ok(hit.optional()?)
}

fn excerpt(text: &str, words: &[String]) -> String {
    let text = text
        .split_whitespace()
        .filter(|word| !word.chars().all(|letter| "#|-*=".contains(letter)))
        .collect::<Vec<_>>()
        .join(" ");
    if text.len() <= EXCERPT {
        return text;
    }
    let lower = text.to_ascii_lowercase();
    let at = words
        .iter()
        .filter_map(|word| lower.find(word.as_str()))
        .min_by_key(|&at| Reverse(matches_near(&lower, at, words)));
    let mut start = text.floor_char_boundary(at.unwrap_or(0).saturating_sub(EXCERPT / 4));
    if start > 0 {
        start += text[start..].find(' ').map_or(0, |space| space + 1);
    }
    let mut end = text.floor_char_boundary((start + EXCERPT).min(text.len()));
    if end < text.len() {
        end = text[start..end]
            .rfind(' ')
            .map_or(end, |space| start + space);
    }
    let before = if start > 0 { "… " } else { "" };
    let after = if end < text.len() { " …" } else { "" };
    format!("{before}{}{after}", &text[start..end])
}

fn matches_near(lower: &str, at: usize, words: &[String]) -> usize {
    let near = &lower[at..lower.floor_char_boundary((at + EXCERPT / 2).min(lower.len()))];
    words
        .iter()
        .filter(|word| near.contains(word.as_str()))
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        db::{
            self,
            tests::{add_item, temporary},
        },
        embed::{DIMENSIONS, quantize},
        extract::Passage,
    };

    fn direction(angle: f32) -> Vec<u8> {
        let mut vector = vec![0.0; DIMENSIONS];
        vector[0] = angle.cos();
        vector[1] = angle.sin();
        quantize(&vector)
    }

    #[test]
    fn words_and_meaning_are_combined() {
        let data = temporary("search");
        db::prepare(&data).unwrap();
        let mut connection = db::open(&data).unwrap();
        let mut add = |kind: &str, title: &str, text: &str, angle: f32| {
            let item = add_item(&connection, kind, &format!("/Files/{title}"), title);
            let change = connection.transaction().unwrap();
            db::store_passages(&change, item, kind, title, vec![Passage::text(text.into())])
                .unwrap();
            change
                .execute(
                    "INSERT INTO vectors SELECT id, item_id, ?2, ?3 FROM passages WHERE item_id = ?1",
                    params![item, kind, direction(angle)],
                )
                .unwrap();
            change.commit().unwrap();
        };
        add("document", "bread.txt", "Knead the dough and bake it", 0.1);
        add(
            "document",
            "tax.txt",
            "Bake is mentioned once in this long note about yearly tax returns",
            1.5,
        );
        add("image", "IMG_1.jpg", "", 0.2);
        add("image", "IMG_2.jpg", "", 1.5);

        let titles = |hits: Vec<Hit>| hits.into_iter().map(|hit| hit.title).collect::<Vec<_>>();
        let found = search(&connection, "how do I bake", Some(&direction(0.0)), "").unwrap();
        assert_eq!(found[0].matched, "both");
        assert_eq!(titles(found), ["bread.txt", "IMG_1.jpg", "tax.txt"]);
        let found = search(
            &connection,
            "bake a sourdough loaf slowly",
            Some(&direction(0.0)),
            "",
        );
        assert_eq!(titles(found.unwrap()), ["bread.txt", "IMG_1.jpg"]);
        assert_eq!(
            titles(search(&connection, "img", None, "image").unwrap()).len(),
            2
        );
        assert_eq!(
            titles(search(&connection, "bake", Some(&direction(0.0)), "image").unwrap()),
            ["IMG_1.jpg"]
        );
        assert!(
            search(&connection, "\"* OR (", None, "")
                .unwrap()
                .is_empty()
        );
        assert!(search(&connection, "", None, "").unwrap().is_empty());
    }

    #[test]
    fn excerpts_show_the_matching_place() {
        let text = format!(
            "{} the wanted sentence é is here {}",
            "filler ".repeat(80),
            "more ".repeat(80)
        );
        let excerpt = excerpt(&text, &["wanted".into(), "sentence".into()]);
        assert!(excerpt.contains("wanted sentence é") && excerpt.len() < EXCERPT + 20);
    }
}
