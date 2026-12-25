//! Suggests a reply in grey where the user is about to write one. Claude or Codex writes it, with the
//! user's own login on this Mac, and only if the user turned that on. Nothing is asked before the
//! user answers a message, and nothing is written into the mail before the user takes it.

use std::{
    path::{Path, PathBuf},
    sync::Mutex,
};

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use mail_core::{Helper, Hold as _, Leash, Setup, Standing, Store, Trouble, describe_conversation};

use crate::{
    Mail,
    command::Command,
    compose::Act,
    links::logs_opens,
    log,
    settings::{self, Choice as _, HelperChoice, Settings},
    theme::{Look, Typeset as _, px},
    tokens::text,
};

/// Of the newest ones, so that they fit in the row.
const MOST_MODELS: usize = 5;
const USUAL_MODEL: &str = "sonnet";
const MOST_BELOW: usize = 20_000;
/// What the text area leaves free above its first line.
const EDITOR_TOP: f32 = 4.;

/// What the chosen helper is like on this Mac, as far as the settings show it.
#[derive(Default)]
pub struct Assistant {
    logins: Vec<PathBuf>,
    /// To choose from: what to call each, and its name.
    models: Vec<(String, SharedString)>,
    program: Option<PathBuf>,
    /// `None` while that is found out.
    standing: Option<Result<Standing, Trouble>>,
    check: Option<(Leash, Task<()>)>,
}

/// Why nothing can be asked.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Lack {
    Off,
    Program(Helper),
    Login(Helper),
    /// There are several, and only the user knows which is right for this mail.
    Choice(Helper),
}

/// What is offered instead of an empty reply.
pub struct Offer {
    state: State,
    /// Ends the program when the offer goes away.
    _leash: Leash,
    _asking: Task<()>,
}

enum State {
    Thinking(Helper),
    Ready(Vec<SharedString>, usize),
    Nothing(SharedString),
}

impl Offer {
    pub fn replies(&self) -> &[SharedString] {
        match &self.state {
            State::Ready(replies, _) => replies,
            _ => &[],
        }
    }

    pub fn reply(&self) -> Option<&SharedString> {
        match &self.state {
            State::Ready(replies, at) => replies.get(*at),
            _ => None,
        }
    }

    pub fn step(&mut self, forward: bool) {
        if let State::Ready(replies, at) = &mut self.state {
            let step = if forward { 1 } else { replies.len() - 1 };
            *at = (*at + step) % replies.len();
        }
    }
}

fn home() -> PathBuf {
    std::env::home_dir().unwrap_or_default()
}

/// A path the way people write it.
pub fn short(path: &Path) -> SharedString {
    match path.strip_prefix(home()) {
        Ok(rest) => format!("~/{}", rest.display()).into(),
        Err(_) => path.display().to_string().into(),
    }
}

/// The login to use: the chosen one, or the only one there is.
fn login(helper: Helper, choice: &HelperChoice, found: &[PathBuf]) -> Result<PathBuf, Lack> {
    match (&choice.login, found) {
        (Some(chosen), _) => Ok(chosen.into()),
        (None, []) => Err(Lack::Login(helper)),
        (None, [only]) => Ok(only.clone()),
        (None, _) => Err(Lack::Choice(helper)),
    }
}

/// How to ask with these settings.
pub fn setup(settings: &Settings) -> Result<Setup, Lack> {
    let helper = settings.suggest.helper().ok_or(Lack::Off)?;
    let choice = settings.helper(helper);
    let program = match &choice.program {
        Some(program) => PathBuf::from(program),
        None => helper.find(&home()).ok_or(Lack::Program(helper))?,
    };
    let usual = (helper == Helper::Claude).then(|| USUAL_MODEL.to_owned());
    Ok(Setup {
        helper,
        program,
        login: login(helper, choice, &helper.logins(&home()))?,
        model: choice.model.clone().or(usual),
        effort: choice.effort.id(),
    })
}

pub fn words(trouble: Trouble, helper: Helper) -> String {
    let name = helper.name();
    match trouble {
        Trouble::NotFound => format!("{name} could not be started"),
        Trouble::SignedOut => format!("{name} is signed out"),
        Trouble::UsedUp => format!("Your {name} plan is used up for now"),
        Trouble::TooSlow => format!("{name} took too long"),
        Trouble::TooOld => format!("{name} is too old, update it"),
        Trouble::Failed | Trouble::Stopped => format!("{name} gave no answer"),
    }
}

/// For the log, which only takes fixed words.
pub fn note(trouble: Trouble) {
    log::note(match trouble {
        Trouble::NotFound => "No help from AI: the program could not be started",
        Trouble::SignedOut => "No help from AI: the program is signed out",
        Trouble::UsedUp => "No help from AI: the plan is used up",
        Trouble::TooSlow => "No help from AI: it took too long",
        Trouble::TooOld => "No help from AI: the program is too old",
        Trouble::Failed => "No help from AI: the program gave no answer",
        Trouble::Stopped => return,
    });
}

impl Lack {
    pub fn words(self) -> String {
        match self {
            Lack::Off => "Turn on Claude or Codex in the settings first".into(),
            Lack::Program(helper) => format!("{} was not found", helper.name()),
            Lack::Choice(helper) => format!("Choose a login for {}", helper.name()),
            Lack::Login(helper) => format!("Nobody is signed in to {}", helper.name()),
        }
    }
}

/// The messages with these keys, as a helper gets them.
pub fn conversation(store: &Mutex<Store>, keys: &[SharedString]) -> String {
    let store = store.hold();
    let read = |key: &SharedString| store.original(key).ok().flatten();
    let messages: Vec<_> = keys.iter().filter_map(read).collect();
    let me = store.account().ok().flatten();
    let me = me.unwrap_or_else(|| crate::fixtures::ME.into());
    let senders = store.senders().unwrap_or_default();
    // What follows may take a moment, and others need the mail too.
    drop(store);
    let name = senders.iter().find(|it| it.usual).map(|it| it.name.clone());
    let addresses: Vec<_> = senders.into_iter().map(|it| it.address).collect();
    describe_conversation(&messages, &me, &addresses, &name.unwrap_or_default())
}

impl Assistant {
    pub fn logins(&self) -> &[PathBuf] {
        &self.logins
    }

    pub fn models(&self) -> &[(String, SharedString)] {
        &self.models
    }

    pub fn program(&self) -> Option<&Path> {
        self.program.as_deref()
    }

    /// Who is signed in, for the row with the logins.
    pub fn who(&self) -> Option<String> {
        let standing = self.standing.as_ref()?.as_ref().ok()?;
        if !standing.signed_in {
            return None;
        }
        Some(match standing.plan.as_str() {
            "" => standing.account.clone(),
            plan => format!("{}, {plan}", standing.account),
        })
    }

    /// In a word, and what to do about it.
    pub fn state(&self, settings: &Settings) -> (&'static str, String) {
        let helper = match setup(settings) {
            Ok(setup) => setup.helper,
            Err(Lack::Off) => return ("Off", String::new()),
            Err(Lack::Program(helper)) => {
                let name = helper.name();
                let about = format!("Install {name} on this Mac, or choose the program below.");
                return ("Not found", about);
            }
            Err(Lack::Login(helper)) => return ("Signed out", sign_in(helper)),
            Err(Lack::Choice(_)) => {
                let about = "There are several logins on this Mac. Choose the right one below.";
                return ("Choose a login", about.into());
            }
        };
        match &self.standing {
            None => (
                "Checking",
                format!("Asks {} who is signed in.", helper.name()),
            ),
            Some(Ok(it)) if it.signed_in => {
                let who = self.who().unwrap_or_default();
                let about = format!("{} {}, signed in as {who}.", helper.name(), it.version);
                ("Ready", about)
            }
            Some(Ok(_) | Err(Trouble::SignedOut)) => ("Signed out", sign_in(helper)),
            Some(Err(trouble)) => ("Does not work", format!("{}.", words(*trouble, helper))),
        }
    }
}

fn sign_in(helper: Helper) -> String {
    let command = helper.name().to_lowercase();
    format!("Open Terminal, run “{command}” and sign in there. Then check again.")
}

impl Mail {
    /// Finds out again what the chosen helper has here, and whether it works.
    pub fn look_for_helper(&mut self, cx: &mut Context<Self>) {
        let settings = settings::get(cx).clone();
        self.assistant = Assistant::default();
        cx.notify();
        let Some(helper) = settings.suggest.helper() else {
            return;
        };
        let choice = settings.helper(helper);
        let mut logins = helper.logins(&home());
        if let Some(chosen) = choice.login.as_ref().map(PathBuf::from)
            && !logins.contains(&chosen)
        {
            logins.push(chosen);
        }
        let chosen = choice.program.as_ref().map(PathBuf::from);
        self.assistant.program = chosen.or_else(|| helper.find(&home()));
        // Without a login there are still those that every login has.
        let login = login(helper, choice, &logins).unwrap_or_default();
        let models = helper.models(&login).into_iter().take(MOST_MODELS);
        // All of Codex's begin alike, and there is not much room.
        let short = |name: String| name.trim_start_matches("GPT-").to_owned().into();
        self.assistant.models = models.map(|(id, name)| (id, short(name))).collect();
        self.assistant.logins = logins;
        let Ok(setup) = setup(&settings) else {
            return;
        };
        let leash = Leash::default();
        let stop = leash.end();
        let check = cx
            .background_executor()
            .spawn(async move { setup.check(&stop) });
        let task = cx.spawn(async move |mail, cx| {
            let standing = check.await;
            let _ = mail.update(cx, |mail, cx| {
                mail.assistant.standing = Some(standing);
                cx.notify();
            });
        });
        self.assistant.check = Some((leash, task));
    }

    /// Asks for a file or folder, and gives its path to the settings.
    pub fn choose_for_helper(
        &mut self,
        folder: bool,
        keep: fn(&mut HelperChoice, String),
        cx: &mut Context<Self>,
    ) {
        let Some(helper) = settings::get(cx).suggest.helper() else {
            return;
        };
        if logs_opens() {
            println!("choose a {}", if folder { "folder" } else { "program" });
            return;
        }
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: !folder,
            directories: folder,
            multiple: false,
            prompt: Some("Choose".into()),
        });
        cx.spawn(async move |mail, cx| {
            let chosen = chosen.await.ok()?.ok()??.pop()?;
            let chosen = chosen.to_str()?.to_owned();
            mail.update(cx, |mail, cx| {
                settings::change(cx, |it| keep(it.helper_mut(helper), chosen));
                mail.look_for_helper(cx);
            })
            .ok()
        })
        .detach();
    }

    /// Asks for replies to the conversation with these messages, for the mail that was just begun.
    pub fn ask_for_replies(&mut self, keys: Vec<SharedString>, cx: &mut Context<Self>) {
        let setup = match setup(settings::get(cx)) {
            Ok(setup) => setup,
            Err(Lack::Off) => return,
            Err(lack) => {
                return self.offer(
                    State::Nothing(lack.words().into()),
                    Leash::default(),
                    Task::ready(()),
                );
            }
        };
        let helper = setup.helper;
        let store = self.drafts_store();
        let leash = Leash::default();
        let stop = leash.end();
        let asking = cx.background_executor().spawn(async move {
            let conversation = conversation(&store, &keys);
            setup.replies(&conversation, &stop)
        });
        let task = cx.spawn(async move |mail, cx| {
            let answer = asking.await;
            let _ = mail.update(cx, |mail, cx| {
                // It is gone if the user began to write or closed the mail, and this task with it.
                let Some(offer) = mail.desk.compose.as_mut().and_then(|it| it.offer.as_mut())
                else {
                    return;
                };
                offer.state = match answer {
                    Ok(replies) => State::Ready(replies.into_iter().map(Into::into).collect(), 0),
                    Err(trouble) => {
                        note(trouble);
                        State::Nothing(words(trouble, helper).into())
                    }
                };
                cx.notify();
            });
        });
        self.offer(State::Thinking(helper), leash, task);
        cx.notify();
    }

    /// Ends whatever a helper is still thinking about, because the user chose another one or none.
    pub fn stop_helpers(&mut self) {
        if let Some(compose) = &mut self.desk.compose {
            compose
                .offer
                .take_if(|it| matches!(it.state, State::Thinking(_)));
        }
        self.give_up_brief();
        self.stop_asking_what_is_meant();
    }

    fn offer(&mut self, state: State, leash: Leash, asking: Task<()>) {
        if let Some(compose) = &mut self.desk.compose {
            compose.offer = Some(Offer {
                state,
                _leash: leash,
                _asking: asking,
            });
        }
    }

    /// The offer, over the text it would go in front of. `below` is that text.
    pub fn render_offer(
        &self,
        offer: &Offer,
        below: &str,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let colors = look.colors;
        let (says, count) = match &offer.state {
            State::Thinking(helper) => (format!("{} is thinking…", helper.name()).into(), 0),
            State::Nothing(why) => (format!("No suggestion: {why}").into(), 0),
            State::Ready(replies, at) => (replies.get(*at)?.clone(), replies.len()),
        };
        let place = match &offer.state {
            State::Ready(_, at) => at + 1,
            _ => 0,
        };
        let below = below.strip_prefix('\n').unwrap_or(below);
        let below = mail_core::beginning(below, MOST_BELOW);
        let take = ("Tab", "Use this", Command::Write(Act::TakeOffer));
        let other = Command::Write(Act::NextOffer(true));
        let hints = (count > 0).then(|| {
            div()
                .mt(px(6.))
                .flex()
                .gap(px(16.))
                .child(self.render_hint("take-offer", take, look, cx))
                .when(count > 1, |this| {
                    this.child(self.render_hint("next-offer", ("Down", "Another", other), look, cx))
                        .child(
                            div()
                                .set(text::KEY_NAME)
                                .text_color(colors.muted)
                                .child(format!("{place} of {count}")),
                        )
                })
        });
        let grey = div()
            .id("offer-text")
            .role(Role::Status)
            .aria_label(match count {
                0 => says.clone(),
                _ => format!("Suggested reply: {says}").into(),
            })
            .text_color(colors.muted)
            .child(says);
        let words = div()
            .id("offer")
            .size_full()
            // The text begins here too.
            .pt(px(EDITOR_TOP))
            .pl(px(10.))
            .pr(px(10.))
            .overflow_y_scroll()
            .set(text::BODY)
            .child(grey)
            .children(hints)
            .child(div().child(SharedString::from(below.to_owned())))
            .on_click(cx.listener(|this, _, window, cx| {
                if let Some(compose) = &this.desk.compose {
                    compose.write_text(window, cx);
                }
            }));
        // Covers the text, but not its empty first line, where the cursor is.
        let cover = div()
            .absolute()
            .top(px(EDITOR_TOP + text::BODY.line_height))
            .bottom_0()
            .left_0()
            .right_0()
            .bg(colors.ground);
        Some(
            div()
                .absolute()
                .size_full()
                .top_0()
                .left_0()
                .child(cover)
                .child(div().absolute().size_full().top_0().left_0().child(words)),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{Helper, HelperChoice, Lack, PathBuf, Settings, login, setup};
    use crate::settings::Suggest;

    #[test]
    fn never_picks_one_of_several_logins() {
        let folder = |name: &str| PathBuf::from(name);
        let (one, other) = (folder("/x/.claude"), folder("/x/.claude-home"));
        let mut choice = HelperChoice::default();
        let find = |choice: &HelperChoice, found: &[PathBuf]| login(Helper::Claude, choice, found);
        assert_eq!(find(&choice, &[]), Err(Lack::Login(Helper::Claude)));
        let only = std::slice::from_ref(&one);
        assert_eq!(find(&choice, only), Ok(one.clone()));
        let both = [one, other.clone()];
        assert_eq!(find(&choice, &both), Err(Lack::Choice(Helper::Claude)));
        choice.login = Some("/x/.claude-home".into());
        assert_eq!(find(&choice, &both), Ok(other));
    }

    #[test]
    fn asks_nobody_until_it_is_turned_on() {
        let settings = Settings::default();
        assert_eq!(settings.suggest, Suggest::Off);
        assert_eq!(setup(&settings), Err(Lack::Off));
    }
}
