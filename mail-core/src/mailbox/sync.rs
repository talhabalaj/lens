//! Copies the list of the newest messages in each inbox tab, then follows Gmail's change history. The
//! messages themselves come later, from `bodies`, so that a slow line shows the inbox soon.

use std::collections::HashSet;

use crate::{
    NewMail, Result, gmail::Gmail, message::Message, places::Followed, quota, store::Store,
};

/// How much of each tab the first sync downloads. Counted per tab, so that a busy one does not
/// leave the others almost empty.
pub const RECENT: usize = 200;
/// The parts of the inbox, by their names in Gmail's search. The first is the one to show first.
const TABS: [&str; 5] = ["primary", "updates", "promotions", "social", "forums"];
/// How far back to ask what is in the primary tab.
const PRIMARY: usize = 500;
/// Small, so that something shows up quickly.
const FIRST_BATCH: usize = 25;
/// Google advises against more calls than this in one request.
pub(crate) const BATCH: usize = 50;

const HISTORY: &str = "history";
const COMPLETE: &str = "complete";
/// How many more times to ask what is in the primary tab. Twice after a change, because Gmail's
/// search can be a moment behind.
const ASK_PRIMARY: &str = "ask_primary";
/// There while a sync changed mail here and did not get to its end. The next one reports that, though it finds
/// everything changed already.
const UNTOLD: &str = "untold";
/// The new mail that was not in the primary tab when it was reported, by the labels of Gmail one
/// of the others. The search may say something else in a moment.
const UNSORTED: &str = "unsorted";
/// How many times to ask while there is such mail.
const ASK_UNSORTED: u32 = 4;

/// What a sync did.
#[derive(Default)]
pub struct Outcome {
    pub changed: bool,
    /// Unread mail that arrived since the last sync.
    pub new: Vec<NewMail>,
}

/// Told how many of how many messages of a first sync are in.
type Progress<'a> = &'a dyn Fn(&mut Store, usize, usize);

pub fn sync(gmail: &Gmail, store: &mut Store, progress: Progress) -> Result<Outcome> {
    let mut started_over = false;
    // Older versions of Lens could leave it like this if they ended at the wrong moment.
    if store.meta(COMPLETE)?.is_some() && store.meta(HISTORY)?.is_none() {
        start_over(gmail, store)?;
    }
    loop {
        let first = store.meta(COMPLETE)?.is_none();
        if first {
            full(gmail, store, progress)?;
        }
        match follow(gmail, store)? {
            Some(mut outcome) => {
                if first {
                    outcome.changed = true;
                    outcome.new.clear();
                }
                let mut unsorted = unsorted(store)?;
                if !outcome.new.is_empty() {
                    unsorted.extend(outcome.new.iter().map(|new| new.id.clone()));
                    store.set_meta(UNSORTED, &unsorted.join(" "))?;
                    store.set_meta(ASK_PRIMARY, &ASK_UNSORTED.to_string())?;
                }
                // Not worth failing for: the mail is here, and the next sync asks again.
                outcome.changed |= sort_primary(gmail, store).unwrap_or(false);
                outcome.new.extend(sorted(store, unsorted, &outcome.new)?);
                return Ok(outcome);
            }
            // Gmail has forgotten our place in its history.
            None if !started_over => {
                started_over = true;
                start_over(gmail, store)?;
            }
            None => return Ok(Outcome::default()),
        }
    }
}

/// Has everything listed again, from a new place in Gmail's history.
fn start_over(gmail: &Gmail, store: &Store) -> Result<()> {
    // The place first: whatever others asked for before is older than that.
    let place = gmail.profile()?.history_id;
    gmail.next_moment();
    store.at_once(|| {
        store.mark_all_stale()?;
        store.set_meta(HISTORY, &place)?;
        store.clear_meta(COMPLETE)
    })
}

fn unsorted(store: &Store) -> Result<Vec<String>> {
    let ids = store.meta(UNSORTED)?.unwrap_or_default();
    Ok(ids.split_whitespace().map(Into::into).collect())
}

/// The mail among this that is in the primary tab by now, without what is reported anyway. The
/// rest stays unsorted for as long as Gmail is asked.
fn sorted(store: &Store, unsorted: Vec<String>, new: &[NewMail]) -> Result<Vec<NewMail>> {
    let (mut found, mut rest) = (vec![], vec![]);
    for id in unsorted {
        match store.is_primary(&id)? {
            true => found.push(id),
            false => rest.push(id),
        }
    }
    if rest.is_empty() || asks_left(store)? == 0 {
        store.clear_meta(UNSORTED)?;
    } else {
        store.set_meta(UNSORTED, &rest.join(" "))?;
    }
    found.retain(|id| !new.iter().any(|new| new.id == *id));
    store.news(&found)
}

/// How many times Gmail was asked about the mail that is not sorted yet. `None` if there is none.
pub(crate) fn times_asked(store: &Store) -> Option<u32> {
    store.meta(UNSORTED).ok()??;
    let left = asks_left(store).ok()?;
    Some(ASK_UNSORTED.saturating_sub(left))
}

fn asks_left(store: &Store) -> Result<u32> {
    let left = store.meta(ASK_PRIMARY)?;
    Ok(left.and_then(|left| left.parse().ok()).unwrap_or_default())
}

/// Asks which mail is in the primary tab, if that may have changed.
fn sort_primary(gmail: &Gmail, store: &mut Store) -> Result<bool> {
    let left = asks_left(store)?;
    if left == 0 {
        return Ok(false);
    }
    let (ids, all) = newest(gmail, TABS[0], PRIMARY)?;
    let moved = store.set_primary(&ids, all)?;
    store.set_meta(ASK_PRIMARY, &(left - 1).to_string())?;
    Ok(moved)
}

/// The newest mail in a tab, and whether that is all of it.
fn newest(gmail: &Gmail, tab: &str, most: usize) -> Result<(Vec<String>, bool)> {
    let mut ids = vec![];
    let mut page = None;
    loop {
        let list = gmail.tab(tab, most - ids.len(), page.as_deref())?;
        ids.extend(list.messages.into_iter().map(|message| message.id));
        page = list.next_page_token;
        if page.is_none() || ids.len() >= most {
            return Ok((ids, page.is_none()));
        }
    }
}

/// Lists the newest messages. Picks up where it stopped if the app was closed halfway.
fn full(gmail: &Gmail, store: &mut Store, progress: Progress) -> Result<()> {
    // Saved before the download, so that whatever changes meanwhile is caught up on after.
    if store.meta(HISTORY)?.is_none() {
        let profile = gmail.profile()?;
        gmail.next_moment();
        store.set_meta("account", &profile.email_address)?;
        store.set_meta(HISTORY, &profile.history_id)?;
    }

    // At the same time, which matters on a slow line.
    let tabs = std::thread::scope(|scope| {
        TABS.map(|tab| scope.spawn(move || newest(gmail, tab, RECENT)))
            .map(|list| list.join().expect("listing a tab panicked"))
    });
    let mut primary = None;
    let mut ids: Vec<String> = vec![];
    let mut listed = HashSet::new();
    for tab in tabs {
        let tab = tab?;
        let new = tab.0.iter().filter(|id| listed.insert((*id).clone()));
        ids.extend(new.cloned());
        primary.get_or_insert(tab);
    }
    let (primary, all) = primary.expect("there are tabs");

    let total = ids.len();
    let mut missing = vec![];
    for id in ids {
        if !store.is_listed(&id)? {
            missing.push(id);
        }
    }
    store.set_primary(&primary, all)?;
    let mut done = total - missing.len();
    progress(store, done, total);
    let (first, rest) = missing.split_at(missing.len().min(FIRST_BATCH));
    for batch in std::iter::once(first).chain(rest.chunks(BATCH)) {
        save(gmail, store, &gmail.summaries(batch)?)?;
        store.set_primary(&primary, all)?;
        done += batch.len();
        progress(store, done, total);
    }
    store.delete_stale()?;
    store.set_meta(ASK_PRIMARY, "1")?;
    store.set_meta(COMPLETE, "1")
}

/// Applies what happened since the last sync. `None` if Gmail no longer knows.
fn follow(gmail: &Gmail, store: &mut Store) -> Result<Option<Outcome>> {
    let since = store.meta(HISTORY)?.unwrap_or_default();
    let mut history = vec![];
    let mut page = None;
    let latest = loop {
        let Some(answer) = gmail.history(&since, page.as_deref())? else {
            return Ok(None);
        };
        history.extend(answer.history);
        page = answer.next_page_token;
        if page.is_none() {
            break answer.history_id;
        }
    };

    let mut outcome = Outcome::default();
    // Not here yet, but perhaps in the inbox now.
    let mut unknown: Vec<String> = vec![];
    let followed = Followed::new(store)?;
    // Not here either, but perhaps in another list now.
    let mut elsewhere: Vec<String> = vec![];
    let mut labels = vec![];
    // Also what is here already: a search may have found it, or a sync that failed halfway.
    let mut arrived: Vec<String> = vec![];
    if !history.is_empty() {
        // An answer from before this must not be saved over it: nobody would hear of it again.
        gmail.next_moment();
    }
    let mut may_move = false;
    // At once, because a message can change twice, and what it was in between is over.
    store.at_once(|| {
        let before = store.total_changes();
        for entry in history {
            for change in entry.messages_added {
                arrived.push(change.message.id.clone());
                if !store.is_listed(&change.message.id)? && !unknown.contains(&change.message.id) {
                    unknown.push(change.message.id);
                }
            }
            let relabeled = entry.labels_added.iter().chain(&entry.labels_removed);
            may_move |= relabeled
                .flat_map(|change| &change.label_ids)
                .any(|label| label == "INBOX" || label.starts_with("CATEGORY_"));
            for change in entry.labels_added {
                if store.is_current(&change.message.id)? {
                    store.add_labels(&change.message.id, &change.label_ids)?;
                    labels.extend(change.label_ids);
                } else if change.label_ids.iter().any(|label| label == "INBOX")
                    && !unknown.contains(&change.message.id)
                {
                    unknown.push(change.message.id);
                } else if followed.may_cover(&change.label_ids, &[]) {
                    elsewhere.push(change.message.id);
                }
            }
            for change in entry.labels_removed {
                store.remove_labels(&change.message.id, &change.label_ids)?;
                if followed.may_cover(&[], &change.label_ids)
                    && !store.is_current(&change.message.id)?
                {
                    elsewhere.push(change.message.id);
                }
            }
            for change in entry.messages_deleted {
                store.delete(&change.message.id)?;
                unknown.retain(|id| *id != change.message.id);
                elsewhere.retain(|id| *id != change.message.id);
            }
        }
        // Gmail also tells what was done here. That is here already, and nobody has to read it again.
        let news = !arrived.is_empty() || !unknown.is_empty() || !elsewhere.is_empty();
        if news || store.total_changes() > before {
            store.set_meta(UNTOLD, "1")?;
        }
        Ok(())
    })?;
    let account = store.account()?;
    learn_labels(gmail, store, account.as_deref(), &labels)?;
    for batch in unknown.chunks(BATCH) {
        // Answers sent from elsewhere belong to the conversations that are here.
        let mut wanted = vec![];
        for message in gmail.summaries(batch)? {
            if has(&message, "INBOX")
                || store.has_thread(&message.thread_id)?
                || followed.covers(&message)
            {
                wanted.push(message);
            }
        }
        save(gmail, store, &wanted)?;
    }
    outcome.new = store.news(&arrived)?;
    elsewhere.sort();
    elsewhere.dedup();
    elsewhere.retain(|id| !unknown.contains(id));
    if !elsewhere.is_empty() {
        followed.get(gmail, store, &elsewhere)?;
    }
    outcome.changed = store.meta(UNTOLD)?.is_some();
    if outcome.changed || may_move {
        let asks = asks_left(store)?.max(2);
        store.set_meta(ASK_PRIMARY, &asks.to_string())?;
    }
    // Last, so that a failure above repeats the work instead of skipping it.
    store.at_once(|| {
        store.clear_meta(UNTOLD)?;
        store.set_meta(HISTORY, &latest)
    })?;
    Ok(Some(outcome))
}

fn has(message: &Message, label: &str) -> bool {
    message.labels.iter().any(|id| id == label)
}

/// Gets the rest of some conversations in the inbox: what was sent from here or archived.
/// Tells whether there was more. `None` if they are all complete.
pub fn complete_threads(gmail: &Gmail, store: &mut Store, limit: usize) -> Result<Option<bool>> {
    let ids = store.partial_threads(limit)?;
    if ids.is_empty() {
        return Ok(None);
    }
    let units = quota::units(40, ids.len());
    let minute = gmail.meter.minute();
    gmail.meter.make_room(units, quota::BACKGROUND, minute);
    complete(gmail, store, &ids, true).map(Some)
}

/// The same for these conversations, and now. `listed` says that they are in the inbox here; what
/// comes with others stays out of its list.
pub(crate) fn complete(
    gmail: &Gmail,
    store: &mut Store,
    ids: &[String],
    listed: bool,
) -> Result<bool> {
    let account = store.account()?;
    let mut more = false;
    for ids in ids.chunks(BATCH) {
        loop {
            let moment = gmail.moment();
            let messages = gmail.threads(ids)?;
            let mut new = false;
            for message in &messages {
                new |= !store.is_current(&message.id)?;
            }
            let is_fresh = || gmail.moment() == moment;
            let account = account.as_deref();
            learn_labels_of(gmail, store, account, &messages)?;
            let saved = match listed {
                true => store.save_if(&messages, account, &is_fresh)?,
                false => store.save_found(&messages, account, &is_fresh)?,
            };
            // Otherwise this may be from before a change, and nothing protects that here any more.
            if saved {
                more |= new;
                break;
            }
        }
        store.set_whole(ids)?;
    }
    Ok(more)
}

pub(crate) fn save(gmail: &Gmail, store: &mut Store, messages: &[Message]) -> Result<()> {
    learn_labels_here(gmail, store, messages)?;
    store.save(messages)
}

/// See `Store::save_if`.
pub(crate) fn save_if(
    gmail: &Gmail,
    store: &mut Store,
    messages: &[Message],
    account: Option<&str>,
    is_fresh: &dyn Fn() -> bool,
) -> Result<bool> {
    learn_labels_of(gmail, store, account, messages)?;
    store.save_if(messages, account, is_fresh)
}

/// Only for the thread that signs in and out, where the account cannot change meanwhile.
pub(crate) fn learn_labels_here(
    gmail: &Gmail,
    store: &mut Store,
    messages: &[Message],
) -> Result<()> {
    let account = store.account()?;
    learn_labels_of(gmail, store, account.as_deref(), messages)
}

fn learn_labels_of(
    gmail: &Gmail,
    store: &mut Store,
    account: Option<&str>,
    messages: &[Message],
) -> Result<()> {
    let labels: Vec<_> = messages
        .iter()
        .flat_map(|message| message.labels.iter().cloned())
        .collect();
    learn_labels(gmail, store, account, &labels)
}

/// Asks for the names of the user's labels, but only when there is a new one.
/// `account` is whose mailbox this was before Gmail was asked about it.
pub(crate) fn learn_labels(
    gmail: &Gmail,
    store: &mut Store,
    account: Option<&str>,
    labels: &[String],
) -> Result<()> {
    for label in labels.iter().filter(|label| label.starts_with("Label_")) {
        if !store.knows_label(label)? {
            store.set_label_names(&gmail.labels()?, account)?;
            break;
        }
    }
    Ok(())
}
