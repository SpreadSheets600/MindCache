use std::{
    cmp::Reverse,
    collections::{BTreeMap, HashMap, HashSet},
};

use anyhow::Result;
use rusqlite::Connection;
use serde::Serialize;

use crate::{
    embed::{DIMENSIONS, quantize, similarity},
    search::{COMMON_WORDS, words},
};

const TITLE_WEIGHT: usize = 3;
const LEAST_USES: usize = 2;
const TOPICS_PER_ITEM: usize = 10;
const RECENT_ITEMS: usize = 250;
const SHOWN_TOPICS: usize = 40;
const LINKS_PER_ITEM: usize = 3;
const NEIGHBOURS: usize = 2;
const VECTORS_PER_ITEM: usize = 8;
const COMMON_SHARE: f64 = 0.4;
const RELATED: f32 = 0.78;
const PLAIN_WORDS: &str = "\
    add added after again against all along also although always among another any anything \
    april archived around article ask august available away back because become been before \
    being below best better between big bit both call called check click com come common contact \
    content cookie cookies copy could day days december did different doi down during each easy \
    edit edited else end enough even every example february few first following found free full \
    general get getting github give given gives going good great group help her here him his \
    home however html http https important include includes including instead isbn january july \
    june just keep know large last later learn least left less let level like list little login \
    long look looking lot made main make many march may might month months more most much must \
    name need never new next nothing november now number october off often old once one only \
    open org original other others out over own page pages part pdf people per place please \
    point possible privacy put read really retrieved right run same say says second section see \
    september set several share she short should side sign simple since site small some \
    something sometimes start still subscribe such sure take tell them thing things think those \
    three through time today together too top try turn two type under until upon use used useful \
    users using usually various version very via view want way website week weeks well whether \
    while wikipedia within without work world would write www year years yes yet youtube";

pub fn topics<'a>(title: &str, texts: impl Iterator<Item = &'a str>) -> Vec<(String, f64)> {
    let mut counts: HashMap<String, usize> = HashMap::new();
    let mut count = |text: &str, weight: usize| {
        let mut previous: Option<String> = None;
        for word in words(text) {
            if !is_telling(&word) {
                previous = None;
                continue;
            }
            if let Some(previous) = previous {
                *counts.entry(format!("{previous} {word}")).or_default() += weight;
            }
            *counts.entry(word.clone()).or_default() += weight;
            previous = Some(word);
        }
    };
    let name = match title.rsplit_once('.') {
        Some((name, ending)) if ending.chars().all(char::is_alphanumeric) => name,
        _ => title,
    };
    count(name, TITLE_WEIGHT);
    texts.for_each(|text| count(text, 1));
    counts.retain(|_, count| *count >= LEAST_USES);
    let total: usize = counts.values().sum();
    let mut ranked: Vec<(String, usize)> = counts.into_iter().collect();
    ranked.sort_by(|left, right| right.1.cmp(&left.1).then_with(|| left.0.cmp(&right.0)));
    ranked.truncate(TOPICS_PER_ITEM);
    ranked
        .into_iter()
        .map(|(term, count)| (term, count as f64 / total as f64))
        .collect()
}

fn is_telling(word: &str) -> bool {
    word.chars().count() >= 3
        && word.chars().all(char::is_alphabetic)
        && !COMMON_WORDS.contains(&word)
        && !PLAIN_WORDS.split(' ').any(|plain| plain == word)
}

#[derive(Serialize)]
pub struct Graph {
    items: Vec<Item>,
    topics: Vec<Topic>,
    links: Vec<Link>,
}

#[derive(Serialize)]
struct Item {
    id: i64,
    kind: String,
    title: String,
    location: String,
}

#[derive(Serialize)]
struct Topic {
    name: String,
    items: usize,
}

#[derive(Serialize)]
#[serde(untagged)]
enum Link {
    Topic { item: i64, topic: String },
    Related { item: i64, related: i64 },
}

type Uses = Vec<(i64, f64)>;

pub fn build(connection: &Connection) -> Result<Graph> {
    let mut items = recent_items(connection)?;
    let ids: HashSet<i64> = items.iter().map(|item| item.id).collect();
    let mut links = Vec::new();
    let topics = shared_topics(connection, &ids, &mut links)?;
    related_items(connection, &items, &mut links)?;
    let linked: HashSet<i64> = links
        .iter()
        .flat_map(|link| match link {
            Link::Topic { item, .. } => [*item, *item],
            Link::Related { item, related } => [*item, *related],
        })
        .collect();
    items.retain(|item| linked.contains(&item.id));
    Ok(Graph {
        items,
        topics,
        links,
    })
}

fn recent_items(connection: &Connection) -> Result<Vec<Item>> {
    let mut query = connection.prepare(
        "SELECT id, kind, title, location FROM items WHERE state = 'ready' ORDER BY changed_at DESC LIMIT ?1",
    )?;
    let rows = query.query_map([RECENT_ITEMS], |row| {
        Ok(Item {
            id: row.get(0)?,
            kind: row.get(1)?,
            title: row.get(2)?,
            location: row.get(3)?,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

fn shared_topics(
    connection: &Connection,
    ids: &HashSet<i64>,
    links: &mut Vec<Link>,
) -> Result<Vec<Topic>> {
    let mut uses: BTreeMap<String, Uses> = BTreeMap::new();
    let mut query = connection.prepare("SELECT item_id, term, weight FROM topics")?;
    let mut rows = query.query([])?;
    while let Some(row) = rows.next()? {
        let item = row.get(0)?;
        if ids.contains(&item) {
            uses.entry(row.get(1)?)
                .or_default()
                .push((item, row.get(2)?));
        }
    }
    let total = ids.len() as f64;
    let most = (total * COMMON_SHARE).max(3.0) as usize;
    uses.retain(|_, items| (2..=most).contains(&items.len()));
    let mut ranked: Vec<(f64, String, Uses)> = uses
        .into_iter()
        .map(|(term, items)| {
            let rarity = (1.0 + total / items.len() as f64).ln();
            let weight: f64 = items.iter().map(|item| item.1).sum();
            (weight * rarity * rarity, term, items)
        })
        .collect();
    ranked.sort_by(|left, right| right.0.total_cmp(&left.0));

    let mut per_item: HashMap<i64, usize> = HashMap::new();
    let mut seen: HashSet<Vec<i64>> = HashSet::new();
    let mut topics = Vec::new();
    for (_, term, items) in ranked {
        if topics.len() == SHOWN_TOPICS {
            break;
        }
        let members: Vec<i64> = items
            .iter()
            .map(|item| item.0)
            .filter(|item| {
                per_item
                    .get(item)
                    .is_none_or(|count| *count < LINKS_PER_ITEM)
            })
            .collect();
        if members.len() < 2 || !seen.insert(members.clone()) {
            continue;
        }
        for &item in &members {
            *per_item.entry(item).or_default() += 1;
            links.push(Link::Topic {
                item,
                topic: term.clone(),
            });
        }
        topics.push(Topic {
            name: term,
            items: members.len(),
        });
    }
    Ok(topics)
}

fn related_items(connection: &Connection, items: &[Item], links: &mut Vec<Link>) -> Result<()> {
    let mut query = connection.prepare("SELECT data FROM vectors WHERE passage_id IN (SELECT id FROM passages WHERE item_id = ?1 ORDER BY seq LIMIT ?2)")?;
    let mut centers: Vec<(i64, &'static str, Vec<u8>)> = Vec::new();
    for item in items {
        let mut sum = vec![0.0_f32; DIMENSIONS];
        let mut rows = query.query([item.id, VECTORS_PER_ITEM as i64])?;
        let mut found = false;
        while let Some(row) = rows.next()? {
            found = true;
            for (total, &value) in sum.iter_mut().zip(row.get_ref(0)?.as_blob()?) {
                *total += f32::from(value.cast_signed());
            }
        }
        if found {
            let group = match item.kind.as_str() {
                "image" | "video" => "visual",
                _ => "text",
            };
            centers.push((item.id, group, quantize(&sum)));
        }
    }
    let mut pairs = HashSet::new();
    for (item, group, center) in &centers {
        let mut near: Vec<(f32, i64)> = centers
            .iter()
            .filter(|other| other.0 != *item && other.1 == *group)
            .map(|other| (similarity(center, &other.2), other.0))
            .filter(|near| near.0 >= RELATED)
            .collect();
        near.sort_by_key(|near| Reverse((near.0 * 10_000.0) as i64));
        for (_, other) in near.into_iter().take(NEIGHBOURS) {
            pairs.insert((*item.min(&other), *item.max(&other)));
        }
    }
    let mut pairs: Vec<(i64, i64)> = pairs.into_iter().collect();
    pairs.sort_unstable();
    links.extend(
        pairs
            .into_iter()
            .map(|(item, related)| Link::Related { item, related }),
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        db::{
            self,
            tests::{add_item, temporary},
        },
        extract::Passage,
    };

    #[test]
    fn items_meet_at_the_topics_they_share() {
        let data = temporary("graph");
        db::prepare(&data).unwrap();
        let mut connection = db::open(&data).unwrap();
        for (title, text) in [
            ("Sourdough basics", "Sourdough starter needs flour"),
            (
                "Rye loaf",
                "A rye sourdough with a long rise. Feed the sourdough. Check it",
            ),
            (
                "Bike repair",
                "Fix the chain, then check it and check again",
            ),
        ] {
            let item = add_item(
                &connection,
                "page",
                &format!("https://example.com/{title}"),
                title,
            );
            let change = connection.transaction().unwrap();
            db::store_passages(
                &change,
                item,
                "page",
                title,
                vec![Passage::text(text.into())],
            )
            .unwrap();
            change.commit().unwrap();
        }
        let graph = build(&connection).unwrap();
        assert_eq!(graph.topics.len(), 1);
        assert_eq!(
            (graph.topics[0].name.as_str(), graph.topics[0].items),
            ("sourdough", 2)
        );
        assert_eq!(graph.items.len(), 2);
    }
}
