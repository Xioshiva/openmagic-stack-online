//! Answers that a player left to the server, see "What the server may answer
//! for you" in `docs/PROTOCOL.md`. The browser page and the 3D table decide the
//! same way in games on one computer.

use online_protocol::{Always, AutoPay, Prefs, Skip, Stops};
use rules_core::*;

/// Where the game is on the way to `skip`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Way {
    Before,
    There,
    Past,
}

pub(crate) fn way(game: &Game, skip: &Option<Skip>) -> Way {
    match skip {
        Some(s) if s.turn == game.turn() => match s.step {
            None => Way::Before,
            Some(step) if game.step() < step => Way::Before,
            Some(step) if game.step() == step => Way::There,
            Some(_) => Way::Past,
        },
        // A turn in the future makes no sense, and would never end.
        _ => Way::Past,
    }
}

/// Whether this choice ends the skipping: whoever does something wants to see
/// what comes of it.
pub(crate) fn acts(decision: &Decision, choice: &Choice) -> bool {
    match decision.kind {
        DecisionKind::Priority => *choice != Choice::Pass,
        _ => matches!(choice, Choice::Attack { .. } | Choice::Block { .. }),
    }
}

/// The option to take for `seat`, whose decision it is, or `None` to ask them.
pub fn automatic(game: &Game, seat: PlayerId, prefs: &Prefs) -> Option<usize> {
    let d = game.decision().filter(|d| d.player == seat)?;
    let find = |c: Choice| d.options.iter().position(|o| *o == c);
    if let DecisionKind::PayMana { life, .. } = d.kind {
        return match prefs.auto_pay {
            AutoPay::Word(Always::Always) => find(Choice::AutoPay),
            AutoPay::If(true) if life == 0 => find(Choice::AutoPay),
            AutoPay::If(_) => None,
        };
    }
    if prefs.full_control {
        return None;
    }
    let way = way(game, &prefs.skip);
    let skipping = way == Way::Before;
    let past_all = skipping && prefs.skip.as_ref().is_some_and(|s| s.whatever_happens);
    let marked = match game.active_player() == seat {
        true => &prefs.stop_at.mine,
        false => &prefs.stop_at.theirs,
    };
    let stop = !past_all && marked.contains(&game.step());
    if d.kind == DecisionKind::DeclareAttackers && skipping && !stop {
        return find(Choice::Done);
    }
    if d.kind != DecisionKind::Priority {
        return (d.options == [Choice::Done]).then_some(0);
    }

    let pass = find(Choice::Pass);
    let can_act = d
        .options
        .iter()
        .any(|o| !matches!(o, Choice::Pass | Choice::TapForMana { .. }));
    let whose = d.whose();
    let top = game.stack().last();
    let theirs = top.is_some_and(|t| t.controller != whose);
    // No step ends before everybody has passed on an empty stack, so this misses none.
    if stop && top.is_none() {
        return None;
    }
    if skipping {
        return if theirs && can_act && !past_all { None } else { pass };
    }
    if prefs.stops == Stops::Always || way == Way::There {
        return None;
    }
    if !can_act {
        return pass;
    }
    if prefs.stops == Stops::Possible {
        return None;
    }
    if top.is_some() {
        return if theirs { None } else { pass };
    }
    let useful = match game.active_player() == whose {
        true => [Step::PrecombatMain, Step::DeclareBlockers, Step::PostcombatMain],
        false => [Step::DeclareAttackers, Step::DeclareBlockers, Step::End],
    };
    if useful.contains(&game.step()) {
        None
    } else {
        pass
    }
}
