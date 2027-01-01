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

pub(crate) fn taps(decision: &Decision, choice: &Choice) -> bool {
    decision.kind == DecisionKind::Priority && matches!(choice, Choice::TapForMana { .. })
}

/// Whether this player has mana that is gone when the step ends.
fn loses_mana(game: &Game, player: PlayerId) -> bool {
    let has_some = game.players().iter().any(|p| p.id == player && p.mana.total() > 0);
    has_some && game.view(player).players[player.0 as usize].mana_leaves.total() > 0
}

/// The option to take for `seat`, whose decision it is, or `None` to ask them.
/// `tapped`: they tapped something for mana in this step, before there was
/// anything to pay.
pub fn automatic(game: &Game, seat: PlayerId, prefs: &Prefs, tapped: bool) -> Option<usize> {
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
    let fleeting = loses_mana(game, whose);
    // Mana that is lost at the end of the step should not go without a word.
    let loses = top.is_none() && can_act && fleeting;
    if skipping {
        return if (theirs && can_act || loses) && !past_all {
            None
        } else {
            pass
        };
    }
    if prefs.stops == Stops::Always || way == Way::There || loses || tapped && fleeting {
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
