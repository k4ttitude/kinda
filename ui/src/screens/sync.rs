//! Reading sync: signing in, syncing, and choosing between two places. There
//! are no mockups for it; it's built of the same rows, facts and buttons as
//! the Wi-Fi screens.

use alloc::{format, string::String};

use embedded_graphics::{pixelcolor::Gray4, prelude::*};

use super::{Ctx, foot_note, keyboard, wifi::buttons};
use crate::{
    clock::{DateTime, Field as Part},
    gfx::Icon,
    nav::{
        Action,
        net::{Do, Net},
        sync::{Agreed, Field, Spot},
    },
    stats::Timestamp,
    strings as s,
    view::{Frame, Row},
};

/// The sync settings: signing in, or what the account is for.
pub fn home<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, ctx: &Ctx<'_>) {
    frame.header(s::SYNC, true);
    match ctx.net.account() {
        None => sign_in(frame, ctx.net),
        Some(account) => {
            let server = format!("{}", account.server);
            let book = ctx.reader.map_or(s::SYNC_NO_BOOK, |r| r.book().title.as_str());
            let place = ctx.reader.map(|r| percent(r.progress())).unwrap_or_default();
            frame.facts(&[(s::SYNC_SERVER, &server), (s::SYNC_USER, &account.user), (s::SYNC_BOOK, book), (s::SYNC_PLACE, &place)]);
            buttons(frame, &[(s::SYNC_NOW, None, true, Action::Net(Do::Sync)), (s::SYNC_SIGN_OUT, None, false, Action::Net(Do::SignOut))]);
            foot_note(frame, if account.server.secure { s::SYNC_NOTE } else { s::SYNC_PLAIN });
        }
    }
}

fn sign_in<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, net: &Net) {
    let sync = net.sync();
    let server = sync.server().strip_prefix("https://").unwrap_or(sync.server());
    let user = if sync.user().is_empty() { s::SYNC_NOT_TYPED } else { sync.user() };
    let password = if sync.has_password() { s::SYNC_TYPED } else { s::SYNC_NOT_TYPED };
    let edit = |field| Action::Net(Do::Edit(field));
    frame.rows(&[
        Row::link(s::SYNC_SERVER, edit(Field::Server)).long_value(server),
        Row::link(s::SYNC_USER, edit(Field::User)).long_value(user),
        Row::link(s::SYNC_PASSWORD, edit(Field::Password)).value(password),
    ]);
    buttons(frame, &[(s::SYNC_DO_SIGN_IN, None, true, Action::Net(Do::SignIn)), (s::SYNC_REGISTER, None, false, Action::Net(Do::Register))]);
    foot_note(frame, net.message().unwrap_or(if sync.is_plain() { s::SYNC_PLAIN } else { s::SYNC_ABOUT }));
}

/// Typing one of the sign-in's fields.
pub fn type_field<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, net: &Net, field: Field) {
    let (title, note) = match field {
        Field::Server => (s::SYNC_SERVER, s::SYNC_SERVER_NOTE),
        Field::User => (s::SYNC_USER, s::SYNC_USER_NOTE),
        Field::Password => (s::SYNC_PASSWORD, if net.can_seal() { s::SYNC_PASSWORD_NOTE } else { s::PASSWORD_NOT_KEPT }),
    };
    frame.header(title, true);
    let eye = (field == Field::Password).then(|| if net.typed_shown() { keyboard::Typed::Shown } else { keyboard::Typed::Hidden });
    keyboard::field(frame, title, net.typed(), eye, net.message().unwrap_or(note));
    keyboard::keyboard(frame, net.layer(), s::OK);
}

/// Both places, for the user to pick one. Back changes nothing.
pub fn choose<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, net: &Net) {
    frame.header(s::SYNC_CHOOSE, true);
    let (Some(ours), Some(theirs)) = (net.sync().ours(), net.sync().theirs()) else { return };
    let (here, there) = (percent(ours.progress), percent(theirs.spot.progress));
    frame.group(s::SYNC_HERE, None);
    frame.facts(&[(s::SYNC_CHAPTER, chapter(ours)), (s::SYNC_PLACE, &here)]);
    frame.group(&theirs.device, None);
    let sent = theirs.sent_at.and_then(|at| DateTime::from_timestamp(Timestamp(at))).map(short_date);
    let facts = [(s::SYNC_CHAPTER, chapter(&theirs.spot)), (s::SYNC_PLACE, there.as_str()), (s::SYNC_SENT, sent.as_deref().unwrap_or(""))];
    frame.facts(facts.get(..if sent.is_some() { 3 } else { 2 }).unwrap_or(&facts));
    let (go, keep) = (format!("{} {there}", s::SYNC_GO_TO), format!("{} {here} {}", s::SYNC_KEEP, s::SYNC_AND_SEND));
    buttons(frame, &[(&go, None, true, Action::Net(Do::TakeTheirs)), (&keep, None, false, Action::Net(Do::SendOurs))]);
    if theirs.at.is_none() {
        foot_note(frame, s::SYNC_ABOUT_THERE);
    }
}

/// The server and this device have the same place.
pub fn agreed<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, net: &Net) {
    frame.header(s::SYNC, true);
    buttons(frame, &[(s::DONE, None, true, Action::Back)]);
    let title = match net.sync().agreed() {
        Agreed::Sent => s::SYNC_SENT_IT,
        Agreed::Same => s::SYNC_SAME,
    };
    let place = net.sync().ours().map(|ours| percent(ours.progress)).unwrap_or_default();
    frame.empty(Icon::Check, title, &format!("{} {place}. {}", s::SYNC_YOUR_PLACE, s::SYNC_WIFI_OFF));
}

fn chapter(spot: &Spot) -> &str {
    if spot.chapter.is_empty() { s::SYNC_NO_CHAPTER } else { &spot.chapter }
}

/// "45.2%": whole percents would often show two places as the same.
fn percent(progress: f32) -> String {
    format!("{:.1}%", progress * 100.0)
}

/// "31 Dec, 21:04".
fn short_date(date: DateTime) -> String {
    let month = s::MONTHS.get(usize::from(date.get(Part::Month)).saturating_sub(1)).copied().unwrap_or("");
    format!("{} {month}, {:02}:{:02}", date.get(Part::Day), date.get(Part::Hour), date.get(Part::Minute))
}
