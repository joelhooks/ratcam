//! Preview the same geometry and variant that fit.equip will put on the rig.
use super::*;
use glam::Vec3;
use ratcam_avatar::{
    mesh::Scene,
    raster::{self, Camera, Canvas, Style},
    rat::{Socket, Sockets},
};
use rune::Pixels;
use std::collections::HashMap;

#[derive(Default)]
pub(crate) struct Browser {
    filter: &'static str,
    thumbnails: HashMap<String, (usize, Pixels)>,
    last_reload: u64,
}

impl Browser {
    pub(crate) fn refresh(&mut self, session: &ratcam_commands::Session) {
        if let Some(a) = session
            .activity
            .iter()
            .rev()
            .find(|a| matches!(a.command.as_str(), "fits.list" | "data.init") && a.ok)
        {
            if a.seq > self.last_reload {
                self.thumbnails.clear();
                self.last_reload = a.seq;
            }
        }
        for id in session.lib.items.keys() {
            let variant = session.model.wardrobe.variant_of(id).unwrap_or_default();
            if self.thumbnails.get(id).is_some_and(|(v, _)| *v == variant) {
                continue;
            }
            let px = thumbnail(&session.lib, id, variant);
            self.thumbnails.insert(id.clone(), (variant, px));
        }
    }
}

fn thumbnail(lib: &fits::Library, id: &str, variant: usize) -> Pixels {
    let mut scene = Scene::default();
    let one = fits::Wardrobe {
        worn: vec![fits::Worn {
            item: id.into(),
            variant,
        }],
        ..Default::default()
    };
    fits::build_fits(lib, &one, &Sockets::default(), &mut scene);
    let mut lo = Vec3::splat(f32::INFINITY);
    let mut hi = -lo;
    // Stroke bounds matter for cable and wire recipes.
    for p in scene
        .tris
        .iter()
        .flat_map(|t| t.p)
        .chain(scene.segs.iter().flat_map(|s| [s.a, s.b]))
    {
        lo = lo.min(p);
        hi = hi.max(p);
    }
    let px = Pixels::new();
    if !lo.is_finite() || !hi.is_finite() {
        return px;
    }
    let half_h = (hi - lo).max_element().max(0.01) * 0.64;
    let cam = Camera::ortho(
        Vec3::new(0.32, 0.35, 1.).normalize(),
        Vec3::Y,
        (lo + hi) * 0.5,
        half_h,
    );
    let mut canvas = Canvas::new(104, 88);
    raster::render(
        &scene,
        &cam,
        &Style {
            bg_top: [0.29, 0.32, 0.37],
            bg_bottom: [0.15, 0.17, 0.20],
            px_scale: 2.,
            ..Style::default()
        },
        &mut canvas,
    );
    px.set(104, 88, canvas.rgba);
    px
}

fn category(socket: Socket) -> &'static str {
    match socket {
        Socket::HeadTop => "Head",
        Socket::Brow | Socket::EyeL | Socket::EyeR | Socket::Nose => "Face",
        Socket::EarL | Socket::EarR => "Ears",
        Socket::Neck | Socket::Back => "Body",
        Socket::PropR => "Props",
    }
}

fn matches_outfit(lib: &fits::Library, wd: &fits::Wardrobe, outfit: &fits::Outfit) -> bool {
    wd.worn.len() == outfit.items.len()
        && outfit.items.iter().all(|(id, variant)| {
            wd.variant_of(id).is_some_and(|v| {
                if variant.is_empty() {
                    v == 0
                } else {
                    lib.items
                        .get(id)
                        .and_then(|item| item.variants.get(v))
                        .is_some_and(|a| &a.id == variant)
                }
            })
        })
}

#[test]
fn outfit_highlight_tracks_variants_not_equip_order() {
    let lib = fits::Library::builtin();
    let mut wd = fits::Wardrobe::default();
    let outfit = lib.outfit("Throne").unwrap();
    wd.wear_outfit(&lib, outfit);
    wd.worn.reverse();
    assert!(matches_outfit(&lib, &wd, outfit));
    assert_eq!(category(lib.items["prop.usb-scepter"].socket), "Props");
    wd.cycle_variant(&lib, "crown.circuit");
    assert!(!matches_outfit(&lib, &wd, outfit));
}

fn tile(s: &State, id: &str, cell: f32) -> El {
    let wd = &s.session.model.wardrobe;
    let item = &s.session.lib.items[id];
    let worn = wd.variant_of(id);
    let on = worn.is_some();
    let locked = wd.locked.contains(id);
    let var = worn
        .and_then(|v| item.variants.get(v))
        .or(item.variants.first());
    let next = worn
        .and_then(|v| item.variants.get((v + 1) % item.variants.len().max(1)))
        .map(|v| v.id.clone());
    let (it, iv, il) = (id.to_owned(), id.to_owned(), id.to_owned());
    let toggle = move |s: &mut State| {
        let cmd = if on { "fit.unequip" } else { "fit.equip" };
        if s.act(cmd, json!({"id": it}), None).is_some() && !s.status.starts_with("swapped") {
            s.status.clear();
        }
    };
    let mut preview = el()
        .key(format!("thumb-{id}"))
        .size(52., 44.)
        .clip_rounded(3.);
    if let Some((_, px)) = s.browser.thumbnails.get(id) {
        preview = preview.pixels(px);
    }
    let name = col()
        .key(format!("item-{id}"))
        .w(cell - 66.)
        .h(26.)
        .child(t(&item.name, 10., 550., FG).w(cell - 66.).truncate())
        .child(t(
            if on { "WORN" } else { item.socket.name() },
            9.,
            600.,
            if on { ACCENT } else { MUTED },
        ));
    let mut buttons = row().gap(3.).items_center().child(
        row()
            .key(format!("var-{id}"))
            .size(if on { 66. } else { cell - 67. }, 17.)
            .gap(4.)
            .px(3.)
            .radius(2.)
            .items_center()
            .fill(HEAD)
            .child(
                el().size(8., 8.)
                    .radius(2.)
                    .fill(var.map(|v| rgbc(v.base)).unwrap_or(MUTED))
                    .border(1., EDGE),
            )
            .child(t(var.map_or("", |v| v.id.as_str()), 9., 500., FG).truncate())
            .on_press(move |s: &mut State| {
                s.act("fit.equip", json!({"id":iv, "variant":next}), None);
            }),
    );
    if on {
        buttons = buttons.child(
            el().key(format!("lock-{id}"))
                .size(29., 17.)
                .px(2.)
                .items_center()
                .radius(2.)
                .fill(if locked { hex(0x5a4316) } else { HEAD })
                .child(t(
                    if locked { "LOCK" } else { "lock" },
                    9.,
                    600.,
                    if locked { GOLD } else { FG },
                ))
                .on_press(move |s: &mut State| {
                    s.act("fit.lock", json!({"id":il,"locked":!locked}), None);
                }),
        );
    }
    row()
        .size(cell, 50.)
        .px(3.)
        .gap(5.)
        .items_center()
        .radius(4.)
        .fill(if on { hex(0x203850) } else { TRACK })
        .border(1., if on { ACCENT } else { EDGE })
        .child(preview.on_press(toggle.clone()))
        .child(col().gap(1.).child(name.on_press(toggle)).child(buttons))
}

pub(super) fn wardrobe(s: &State) -> El {
    let iw = RIGHT_W - 16.;
    let wd = &s.session.model.wardrobe;
    let lib = &s.session.lib;
    let mut body = col().padding(8.).gap(4.);
    let mut filters = row().gap(4.);
    let selected = s.browser.filter;
    let mut grid = row().w(iw).gap(4.).flex_wrap();
    let mut visible = 0;
    for key in ["", "Worn", "Head", "Face", "Ears", "Body", "Props"] {
        let matches = |item: &&fits::Item| match key {
            "" => true,
            "Worn" => wd.is_worn(&item.id),
            _ => category(item.socket) == key,
        };
        let count = lib.items.values().filter(matches).count();
        let label = format!("{}  {count}", if key.is_empty() { "All" } else { key });
        filters = filters.child(
            button(
                format!("filter-{key}"),
                &label,
                selected == key,
                0.,
                move |s| s.browser.filter = key,
            )
            .w_fit(),
        );
        if selected == key {
            visible = count;
            let mut items: Vec<_> = lib.items.values().filter(matches).collect();
            items.sort_by_key(|item| (!wd.is_worn(&item.id), category(item.socket), &item.name));
            for item in items {
                grid = grid.child(tile(s, &item.id, (iw - 9.) / 3.));
            }
        }
    }
    if visible == 0 {
        grid = grid.child(t("No matching items", 11., 500., MUTED).padding(8.));
    }
    body = body.child(filters);
    let mut outfits = row().gap(4.).flex_wrap();
    for o in &lib.outfits {
        let name = o.name.clone();
        outfits = outfits.child(
            button(
                format!("outfit-{name}"),
                &o.name,
                matches_outfit(lib, wd, o),
                0.,
                move |s| {
                    s.act("outfit.load", json!({"name":name}), None);
                },
            )
            .w_fit(),
        );
    }
    let actions = row()
        .gap(4.)
        .child(
            button("fit-random".into(), "RANDOMISE", false, 0., |s| {
                s.seed = s.seed.wrapping_add(1);
                s.act("fit.randomize", json!({"seed":s.seed}), None);
            })
            .w_fit(),
        )
        .child(
            button("fit-save".into(), "SAVE OUTFIT", false, 0., |s| {
                s.saved += 1;
                s.act(
                    "outfit.save",
                    json!({"name":format!("Saved {}",s.saved)}),
                    None,
                );
            })
            .w_fit(),
        )
        .child(
            button("fit-clear".into(), "CLEAR", false, 0., |s| {
                s.act("fit.clear", json!({}), None);
            })
            .w_fit(),
        );
    body = body.child(
        row()
            .w(iw)
            .justify_between()
            .child(
                col()
                    .key("outfits")
                    .size(iw - 226., 23.)
                    .scroll(rune::ScrollSpec {
                        stick_bottom: false,
                    })
                    .child(outfits),
            )
            .child(actions),
    );
    body = body.child(
        col()
            .key(format!("items-{selected}"))
            .size(iw, 212.)
            .scroll(rune::ScrollSpec {
                stick_bottom: false,
            })
            .child(grid),
    );
    let bad = [
        "conflict",
        "requires",
        "locked",
        "not_found",
        "invalid",
        "io:",
        "failed",
        "unknown",
    ];
    let color = if bad.iter().any(|b| s.status.contains(b)) {
        RED
    } else {
        MUTED
    };
    body = body.child(
        t(display_paths(&s.status), 10., 500., color)
            .w(iw)
            .truncate_middle(),
    );
    panel("WARDROBE · FITS LIBRARY", RIGHT_W, 338., body)
}
