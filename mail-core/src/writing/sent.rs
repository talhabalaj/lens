//! Finds a mail among what was sent, when nobody heard what became of it.

use crate::{
    Person, Result,
    compose::{self, Draft, message_ids},
    gmail::Gmail,
    message::Message,
};

/// A mail to look for.
pub(crate) struct Wanted<'a> {
    pub draft: &'a Draft,
    /// The `Message-ID` that this gave it.
    pub name: &'a str,
    /// The conversation where it would be.
    pub thread: Option<&'a str>,
    /// It cannot have gone out before this.
    pub since: i64,
}

/// How many of the mails sent since then to look at. There are rarely more than a few.
const MOST: usize = 25;

/// By its `Message-ID`. In case Gmail gave it another one, also by what it says. That is only a
/// guess, and a wrong one would lose the mail, so the text has to be the same and the draft must
/// be gone.
pub(crate) fn find(
    gmail: &Gmail,
    wanted: &Wanted,
    draft_is_gone: impl FnOnce() -> Result<bool>,
) -> Result<Option<Message>> {
    // The clocks may differ a little.
    let since = wanted.since - 60_000;
    let mut ids: Vec<String> = vec![];
    let searches = [
        (!wanted.name.is_empty()).then(|| format!("rfc822msgid:{}", wanted.name)),
        Some(format!("in:sent after:{}", since.max(0) / 1000)),
    ];
    for search in searches.into_iter().flatten() {
        for (id, _) in gmail.search(&search, MOST)?.0 {
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
    }
    let mut found = gmail.summaries(&ids)?;
    let thread: Vec<_> = wanted.thread.map(str::to_owned).into_iter().collect();
    found.extend(gmail.threads(&thread)?);
    let has = |message: &Message, label: &str| message.labels.iter().any(|it| it == label);
    found.retain(|message| has(message, "SENT") && !has(message, "DRAFT"));

    let name = format!("<{}>", wanted.name);
    let same_name = |message: &Message| {
        message_ids(&message.headers.id).contains(&name)
            || message_ids(&message.original_id).contains(&name)
    };
    if let Some(at) = found.iter().position(same_name) {
        return Ok(Some(found.swap_remove(at)));
    }

    let draft = wanted.draft;
    let written = |list: &str| addresses(&compose::read_people(list).unwrap_or_default());
    let (to, cc) = (written(&draft.to), written(&draft.cc));
    found.retain(|message| {
        let subject = message.subject.trim();
        message.date >= since
            && subject.trim_start_matches("(no subject)") == draft.subject.trim()
            && addresses(&message.recipients.to) == to
            && addresses(&message.recipients.cc) == cc
    });
    if found.is_empty() || !draft_is_gone()? {
        return Ok(None);
    }
    let ids: Vec<_> = found.iter().map(|message| message.id.clone()).collect();
    let texts = gmail.contents(&ids)?;
    // Programs on the way may end lines in another way.
    let same_text = |text: &str| text.split_whitespace().eq(draft.body.split_whitespace());
    let same = texts
        .into_iter()
        .find(|it| it.text.as_deref().is_some_and(same_text));
    Ok(same.and_then(|same| found.into_iter().find(|message| message.id == same.id)))
}

fn addresses(people: &[Person]) -> Vec<String> {
    let mut people: Vec<_> = people.iter().map(|it| it.address.to_lowercase()).collect();
    people.sort();
    people
}
