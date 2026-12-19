//! Command, activity and review column; all edits still enter through State::act.
use super::*;
use ratcam_commands::{Effect, catalogue::catalogue};
use rune::{ScrollSpec, text_input};
use serde_json::Value;

pub(crate) fn last_round() -> Option<Value> {
    let path = std::env::var_os("RATCAM_SCOREBOARD")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| ratcam_commands::data::root().0.join("scoreboard.json"));
    let data: Value = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    data["rounds"].as_array()?.iter().rev().find(|r| r["keep"].is_boolean()).cloned()
}

fn palette(s: &State) -> El {
    let w = LEFT_W - 16.;
    let field = text_input(&s.query, TextStyle::new(12., 500.))
        .key("command-search")
        .single_line()
        .size(w, 30.)
        .padding(6.)
        .radius(4.)
        .border(1., ACCENT)
        .fill(TRACK)
        .color(FG)
        .placeholder("Find a command or enter name {params}", MUTED)
        .label("Command palette")
        .on_edit(|s: &mut State| &mut s.query);
    let input = s.query.text.trim();
    let (query, params) = input.split_once(char::is_whitespace).unwrap_or((input, ""));
    let query = query.to_lowercase();
    let mut list = col().w(w).gap(2.);
    // These are executable examples, not fabricated activity.
    let examples = [
        ("expression.apply", "Curious whisking", json!({"preset":"curious-whisking"})),
        ("gaze.target", "Look at camera", json!({"view":"persp"})),
        ("outfit.load", "Throne", json!({"name":"Throne"})),
        ("camera.view", "Reset perspective", json!({"view":"persp","reset":true})),
        ("emotion.set", "Alert", json!({"valence":0.25,"arousal":0.8})),
        ("rig.reset", "Neutral pose", json!({})),
        ("fits.list", "Reload wardrobe", json!({})),
        ("time.set", "Back to start", json!({"t":0.0})),
    ];
    let mut commands: Vec<_> = catalogue().iter().filter(|c| c.name.contains(&query)).collect();
    commands.sort_by_key(|c| examples.iter().position(|e| e.0 == c.name).unwrap_or(examples.len()));
    if commands.is_empty() {
        list = list.child(t("No matching commands", 11., 500., MUTED));
    }
    for command in commands {
        let name = command.name;
        let example = examples.iter().find(|e| e.0 == name);
        let args = if params.is_empty() {
            Some(example.map_or(json!({}), |e| e.2.clone()))
        } else {
            serde_json::from_str(params).ok()
        };
        let desc = if params.is_empty() {
            example.map_or(command.description, |e| e.1)
        } else {
            params
        };
        let (effect, tint) = match command.effect {
            Effect::Edit => ("EDIT", AGENT),
            Effect::Files => ("FILES", GOLD),
            Effect::Read => ("READ", GREEN),
            Effect::Live => ("LIVE", RED),
        };
        list = list.child(
            row()
                .key(format!("run-{name}"))
                .size(w, 26.)
                .items_center()
                .px(5.)
                .gap(6.)
                .radius(3.)
                .hover(HEAD)
                .role("button")
                .label(format!("Run {name}"))
                .child(t(name, 11., 600., FG).w(125.).truncate())
                .child(t(effect, 9., 700., tint).w(36.))
                .child(t(desc, 10.5, 450., MUTED).w(w - 186.).truncate())
                .on_press(move |s: &mut State| {
                    let Some(args) = &args else {
                        s.status = "Invalid JSON parameters".into();
                        return;
                    };
                    if let Some(result) = s.act(name, args.clone(), None) {
                        if command.effect == Effect::Read {
                            s.status = result.to_string();
                        }
                    }
                }),
        );
    }
    panel(
        "COMMAND PALETTE",
        LEFT_W,
        304.,
        col().padding(8.).gap(6.).child(field).child(
            col()
                .key("commands")
                .size(w, 228.)
                .scroll(ScrollSpec { stick_bottom: false })
                .child(list),
        ),
    )
}

fn timeline(s: &State) -> El {
    let w = LEFT_W - 16.;
    let mut list = col().gap(4.).w(w);
    if s.session.display.activity {
        for a in &s.session.activity {
            let (source, tint) = match a.source {
                Source::Ui => ("UI", GREEN),
                Source::Socket => ("AGENT", ACCENT),
                Source::Cli => ("CLI", AGENT),
                Source::Batch => ("BATCH", GOLD),
                Source::Performance => ("PERF", RED),
            };
            let mark = el()
                .size(9., 9.)
                .radius(5.)
                .fill(if a.undo_point { FG } else { tint })
                .border(2., tint);
            list = list.child(
                row()
                    .size(w, 42.)
                    .gap(7.)
                    .child(col().w(12.).items_center().child(mark).child(el().size(1., 31.).fill(EDGE)))
                    .child(
                        col()
                            .gap(3.)
                            .child(
                                row()
                                    .gap(6.)
                                    .items_center()
                                    .child(t(source, 9., 700., tint).w(40.))
                                    .child(t(format!("#{:03}", a.seq), 10., 500., MUTED))
                                    .child(t(&a.command, 12., 600., if a.ok { FG } else { RED }))
                                    .child(t(if a.undo_point { "UNDO POINT" } else { "" }, 9., 600., ACCENT)),
                            )
                            .child(t(display_paths(&a.note), 10.5, 450., MUTED).w(w - 26.).truncate()),
                    ),
            );
        }
    } else {
        list = list.child(t("Activity hidden · enable AGENT to show calls", 11., 500., MUTED));
    }
    let history = format!("{} undo  /  {} redo", s.session.undo.len(), s.session.redo.len());
    panel(
        "AGENT ACTIVITY TIMELINE",
        LEFT_W,
        306.,
        col()
            .padding(8.)
            .gap(6.)
            .child(
                col()
                    .key("calls")
                    .size(w, 235.)
                    .scroll(ScrollSpec { stick_bottom: false })
                    .child(list),
            )
            .child(
                row()
                    .w(w)
                    .justify_between()
                    .child(t(history, 10., 600., FG))
                    .child(t(display_paths(&s.socket), 10., 500., MUTED).max_w(w - 110.).truncate_middle()),
            ),
    )
}

fn council(s: &State) -> El {
    let w = LEFT_W - 16.;
    let mut body = col().padding(8.).gap(10.);
    if let Some(r) = &s.council {
        let keep = r["keep"] == true;
        let color = if keep { GREEN } else { GOLD };
        let title = format!(
            "Round {:03}   /   {}",
            r["round"].as_u64().unwrap_or_default(),
            r["sha"].as_str().unwrap_or_default().chars().take(7).collect::<String>()
        );
        body = body.child(row().w(w).justify_between().child(t(title, 12., 600., FG)).child(t(
            if keep { "KEPT" } else { "REVERTED" },
            11.,
            700.,
            color,
        )));
        let mut votes = row().gap(6.);
        for family in ["claude", "gpt", "gemini"] {
            let judge = &r["per_family"][family];
            let (label, tint) = match judge["prefers_candidate"].as_bool() {
                Some(true) => ("FOR", GREEN),
                Some(false) => ("NOT FOR", MUTED),
                None => ("NO VOTE", MUTED),
            };
            votes = votes.child(
                col()
                    .w((w - 12.) / 3.)
                    .padding(7.)
                    .gap(5.)
                    .fill(HEAD)
                    .radius(4.)
                    .child(t(family.to_uppercase(), 10., 700., FG))
                    .child(t(label, 12., 700., tint))
                    .child(t(format!("Editor  {} / 10", judge["cand"]["editor_ui"]), 10., 500., FG))
                    .child(t(format!("Rig       {} / 10", judge["cand"]["rig_ui"]), 10., 500., MUTED)),
            );
        }
        body = body
            .child(votes)
            .child(t(r["note"].as_str().unwrap_or_default(), 11., 500., MUTED).w(w).wrap().max_lines(2))
            .child(
                row()
                    .w(w)
                    .justify_between()
                    .child(t(format!("{} / 3 for candidate", r["votes"]), 12., 600., color))
                    .child(t(format!("Editor mean   {} / 10", r["cand_mean"]["editor_ui"]), 11., 600., FG)),
            );
    } else {
        body = body
            .child(t("No judged rounds", 13., 600., FG))
            .child(t("Load scoreboard.json from the data folder.", 11., 500., MUTED));
    }
    panel("COUNCIL   /   LAST VERDICT", LEFT_W, BODY_H - 610. - 2. * GAP, body)
}

pub(super) fn column(s: &State) -> El {
    col().w(LEFT_W).gap(GAP).child(palette(s)).child(timeline(s)).child(council(s))
}
