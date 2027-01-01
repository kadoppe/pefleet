//! Only reviewed, fixed checks can reach a subsequent writer.
use super::*;
use pefleet_kernel::card_times::clarification::{Evidence, REASONS, labels};
use std::path::Path;

const CHECKS: [(&str, &str); 7] = [
    (
        "Before a workaround state whose task fails, when and with what consequence.",
        "Remove the retry proposal. Can the reader still tell why an export failed and who cannot get the file?",
    ),
    (
        "Keep the exact unfamiliar label and explain its effect.",
        "Explain what Sync does without renaming it.",
    ),
    (
        "Name the actor of each action.",
        "Distinguish who saves a reply, collects it and acts on it.",
    ),
    (
        "Bound the affected set and name what stays unchanged.",
        "For cache removal identify both affected and unaffected workspaces.",
    ),
    (
        "Spell out the choices and the effect of waiting.",
        "For migration say what stays running with either choice.",
    ),
    (
        "Give a cost of each alternative.",
        "For faster backups compare recovery costs with waiting.",
    ),
    (
        "Name who still must act after yes.",
        "For a prepared release say who still authorizes publication.",
    ),
];

fn suggestion(i: usize) -> Value {
    json!({"check":CHECKS[i].0,"regression":CHECKS[i].1})
}

pub(crate) fn suggestions(report: &mut Value) {
    for finding in report["findings"].as_array_mut().into_iter().flatten() {
        if let Some((_, reason)) = finding["key"].as_str().and_then(|k| k.split_once('-'))
            && let Some(i) = REASONS.iter().position(|r| *r == reason)
        {
            finding["suggestion"] = suggestion(i);
        }
    }
}

fn stamp(worker: bool, mask: u8) -> String {
    format!("v1-{}-{mask}", if worker { "worker" } else { "operator" })
}

fn active(cards: &Cards, home: &str, worker: bool) -> Result<u8, String> {
    let at = now();
    let records = cards.record(Path::new(home), at)?;
    Ok(records
        .cards
        .iter()
        .filter_map(|k| Evidence::read(&k.card))
        .filter(|e| e.first >= at - crate::cards::KEPT && e.first <= at)
        .fold(0, |bits, e| bits | e.gaps[usize::from(worker)]))
}

pub(super) fn guidance(engine: &Engine, role: &str) -> Done {
    let worker = match role {
        "worker" => true,
        "operator" => false,
        _ => return told("expected worker or operator"),
    };
    need_queue(engine)?;
    let home = Place::of(&engine.settings)?
        .home
        .ok_or("missing queue".to_string())?;
    let mask = active(&Cards::of(engine.settings.given.as_ref())?, &home, worker)?;
    let checks: Vec<_> = CHECKS
        .iter()
        .enumerate()
        .filter(|(i, _)| mask & (1 << i) != 0)
        .map(|(_, c)| c.0)
        .collect();
    let mut guide = json!({"stamp":stamp(worker,mask),"checks":checks});
    if worker {
        guide["writing"] = json!(
            "Read the title and opening without chat. Who does what, where and when? Explain unfamiliar labels by effect. For a blocker show who is affected and whether the remedy helps. Locate each finding and say what it proves. Separate local tests, CI and target observations. Flag unsupported or unknown environments. Never invent examples or history. Compare alternatives and waiting on equal terms. Distinguish refusal from rework. Say who still acts after approval. For replies distinguish saving, collecting, acting and warnings. A receipt proves no action. On edits address the clarification and recheck names, references, IDs and scope."
        );
    }
    say(&guide.to_string());
    Ok(())
}

pub(super) fn exposure(cards: &Cards, card: &Card, wish: &Wish) -> Option<u8> {
    let worker = card.worker.is_some();
    let used = wish.used?;
    active(cards, card.home.as_deref()?, worker)
        .ok()
        .filter(|m| stamp(worker, *m) == used)
}

pub(super) fn issue(
    engine: &Engine,
    mask: Option<u8>,
    card: &mut Card,
    previous: Option<&Card>,
    wish: &Wish,
) -> Done {
    if card.home.is_none() || card.to.is_some() {
        return Ok(());
    }
    let Some(instance) = card
        .home
        .as_deref()
        .and_then(|h| crate::cards::instance(Path::new(h)))
    else {
        return Ok(());
    };
    let worker = card.worker.is_some();
    let old = previous
        .and_then(Evidence::read)
        .filter(|e| e.instance == instance);
    if let Some(id) = wish.revision
        && old.as_ref().is_none_or(|e| e.revision != id)
    {
        return told("the previous revision is no longer current");
    }
    let nonce: Result<String, _> = (0..4).map(|_| crate::chain::random_digits()).collect();
    let Ok(revision) = nonce else { return Ok(()) };
    let language = match engine.settings.card_language().to_lowercase().as_str() {
        "japanese" | "ja" | "ja-jp" => 1,
        "english" | "en" => 2,
        _ => 0,
    };
    let mut e = Evidence {
        instance,
        root: revision.clone(),
        revision,
        first: card.asked_at,
        worker,
        language,
        mask,
        ..Default::default()
    };
    if let (Some(prev), Some(old)) = (previous, old) {
        e.root = old.root.clone();
        e.first = old.first;
        e.generation = old.generation.saturating_add(1);
        e.mixed = old.mixed || old.mask != mask || old.worker != worker || old.language != language;
        e.gaps = old.gaps;
        e.incomplete = old.missing(prev);
    } else if previous.is_some() {
        e.incomplete = true
    }
    e.save(card);
    Ok(())
}

pub fn run(engine: &Engine, words: &[&str]) -> Done {
    need_queue(engine)?;
    engine.settings.check_home()?;
    let place = Place::of(&engine.settings)?;
    let cards = Cards::of(engine.settings.given.as_ref())?;
    let locked = lock(engine, &cards)?;
    let queue = engine.store.read()?;
    let instance = place
        .home
        .as_deref()
        .and_then(|h| crate::cards::instance(Path::new(h)));
    let mut rows = Vec::new();
    for mut card in cards
        .open_in(place.home.as_deref())
        .into_iter()
        .filter(|c| c.home == place.home && c.home.is_some() && !place.is_over(c, Some(&queue)))
    {
        let Some(mut e) = Evidence::read(&card) else {
            continue;
        };
        if Some(&e.instance) != instance.as_ref() || e.first < now() - crate::cards::KEPT {
            continue;
        }
        let answers: Vec<_> = (0..card.answers.len())
            .map(|i| e.answer(&card, i))
            .collect();
        let replies: Vec<_> = (0..e.replies.last().map_or(0, |i| i + 1))
            .map(|i| e.replies.contains(&i).then(|| e.reply(i)))
            .collect();
        if let ["--record", handle, words @ ..] = words {
            let answer = answers.iter().position(|h| h == handle);
            if *handle != e.revision
                && answer.is_none()
                && !replies.iter().flatten().any(|h| h == handle)
            {
                continue;
            }
            if answer.is_some_and(|i| card.answers[i].taken_at.is_none()) {
                return told("answer has not been taken");
            }
            let Some(bits) = labels(words) else {
                return told("incomplete or unknown clarification labels");
            };
            if !e.assess(handle, bits) {
                return told("clarification limit reached");
            }
            e.save(&mut card);
            locked.write(&card)?;
            let checks: Vec<_> = (0..7)
                .filter(|i| bits & (1 << i) != 0)
                .map(suggestion)
                .collect();
            say(&json!(checks).to_string());
            return Ok(());
        }
        rows.push(json!({"name":card.name,"goal":card.goal,"revision":e.revision,"answers":answers,"replies":replies,"assessed":e.assessments.keys().collect::<Vec<_>>()}));
    }
    if words != ["--pending"] {
        return told("expected --pending or --record with a current handle and labels");
    }
    say(&json!(rows).to_string());
    Ok(())
}
