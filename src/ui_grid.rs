// ============================================================================
// ui_grid.rs — mode Grille (« Poster Gallery ») de Copy Launcher
//   Affiche chaque jeu sous forme d'affiche verticale 600x900 (avec repli sur
//   header.jpg ou monogramme dégradé), badges flottants (En cours, Metacritic,
//   Trainer FLiNG) et barre d'actions épurée (icône Play vert, icône WeMod bleu,
//   Stop rouge si actif, et petite flèche ▾ vers toutes les options du jeu).
// ============================================================================

use std::path::PathBuf;
use std::rc::Rc;

use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, ContentFit, DropDown, GestureClick, Image, Label, MenuButton,
    Orientation, Overflow, Overlay, Picture, Popover, Separator,
};

use crate::config::{AppRoot, Game};
use crate::metadata::{self, GameMetadata};

const POSTER_W: i32 = 212;
const POSTER_H: i32 = 296;

pub struct GridCardActions {
    pub on_launch: Box<dyn Fn(Option<PathBuf>, Option<PathBuf>)>,
    pub on_launch_wemod: Box<dyn Fn(Option<PathBuf>, &Button)>,
    pub on_stop: Box<dyn Fn()>,
    pub on_info: Rc<dyn Fn()>,
    pub on_edit: Box<dyn Fn()>,
    pub on_download_trainer: Box<dyn Fn(&Button)>,
    pub on_find_trainer: Box<dyn Fn()>,
    pub on_sync: Box<dyn Fn()>,
    pub on_log: Box<dyn Fn()>,
    pub on_launch_opts: Box<dyn Fn()>,
    pub on_remove: Box<dyn Fn()>,
    pub on_refresh: Rc<dyn Fn()>,
}

fn short_trainer_label(name: &str) -> String {
    let decoded = name.replace("%20", " ");
    if decoded.chars().count() > 26 {
        let mut s: String = decoded.chars().take(24).collect();
        s.push('…');
        s
    } else {
        decoded
    }
}

fn monogram_initials(title: &str) -> String {
    let words: Vec<&str> = title
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    if words.len() >= 2 {
        let a = words[0].chars().next().unwrap_or('G');
        let b = words[1].chars().next().unwrap_or('M');
        format!("{a}{b}").to_uppercase()
    } else {
        title
            .chars()
            .filter(|c| c.is_alphanumeric())
            .take(2)
            .collect::<String>()
            .to_uppercase()
    }
}

fn monogram_gradient_class(title: &str) -> &'static str {
    const CLASSES: [&str; 6] = [
        "monogram-grad-0",
        "monogram-grad-1",
        "monogram-grad-2",
        "monogram-grad-3",
        "monogram-grad-4",
        "monogram-grad-5",
    ];
    let hash: usize = title
        .bytes()
        .fold(5381usize, |acc, b| acc.wrapping_mul(33).wrapping_add(b as usize));
    CLASSES[hash % CLASSES.len()]
}

fn short_card_subtitle(meta: Option<&GameMetadata>, game: &Game) -> String {
    if let Some(m) = meta {
        let studio = m
            .developers
            .first()
            .or_else(|| m.publishers.first())
            .map(String::as_str)
            .unwrap_or("");
        let year = m
            .release_date
            .split(|c: char| !c.is_ascii_digit())
            .find(|t| t.len() == 4 && (t.starts_with("19") || t.starts_with("20")));
        match (!studio.is_empty(), year) {
            (true, Some(y)) => return format!("{studio} • {y}"),
            (true, None) => return studio.to_string(),
            (false, Some(y)) => return y.to_string(),
            (false, None) => {}
        }
        if let Some(genre) = m.genres.first() {
            return genre.clone();
        }
    }
    game.exe
        .file_name()
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Windows (.exe)".to_string())
}

fn build_poster_visual(root: &AppRoot, game: &Game) -> GtkBox {
    let wrap = GtkBox::new(Orientation::Vertical, 0);
    wrap.set_size_request(POSTER_W, POSTER_H);
    wrap.set_overflow(Overflow::Hidden);
    wrap.add_css_class("grid-poster-wrap");

    let poster = metadata::poster_path(root, &game.exe);
    let header = metadata::cover_path(root, &game.exe);
    let chosen = if poster.is_file() {
        Some(poster)
    } else if header.is_file() {
        Some(header)
    } else {
        None
    };

    if let Some(img_path) = chosen {
        let pic = Picture::for_filename(&img_path);
        pic.set_content_fit(ContentFit::Cover);
        pic.set_can_shrink(true);
        pic.set_size_request(POSTER_W, POSTER_H);
        pic.set_hexpand(true);
        pic.set_vexpand(true);
        wrap.append(&pic);
    } else {
        let mono = GtkBox::new(Orientation::Vertical, 10);
        mono.set_size_request(POSTER_W, POSTER_H);
        mono.set_valign(Align::Fill);
        mono.set_halign(Align::Fill);
        mono.set_vexpand(true);
        mono.add_css_class(monogram_gradient_class(&game.name));

        let center = GtkBox::new(Orientation::Vertical, 8);
        center.set_valign(Align::Center);
        center.set_halign(Align::Center);
        center.set_vexpand(true);
        center.set_margin_start(14);
        center.set_margin_end(14);

        let initials = Label::new(Some(&monogram_initials(&game.name)));
        initials.add_css_class("monogram-letters");

        let cap = Label::new(Some(&game.name));
        cap.set_wrap(true);
        cap.set_justify(gtk4::Justification::Center);
        cap.set_max_width_chars(18);
        cap.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        cap.set_lines(2);
        cap.add_css_class("monogram-caption");

        center.append(&initials);
        center.append(&cap);
        mono.append(&center);
        wrap.append(&mono);
    }
    wrap
}

/// Construit une carte complète de jeu pour la vue Grille (`FlowBox`).
pub fn build_grid_card(
    game: &Game,
    root: &AppRoot,
    is_running: bool,
    actions: GridCardActions,
) -> GtkBox {
    let card = GtkBox::new(Orientation::Vertical, 0);
    card.set_size_request(POSTER_W, -1);
    card.add_css_class("grid-card");
    if is_running {
        card.add_css_class("grid-card-running");
    }

    let cached_meta = metadata::load_cached(root, &game.exe);
    if cached_meta.is_none() {
        let on_ref = actions.on_refresh.clone();
        crate::ui_metadata::ensure_game_metadata_async(root.clone(), game.clone(), move |res| {
            if res.is_ok() {
                (on_ref)();
            }
        });
    } else if !metadata::poster_path(root, &game.exe).is_file() {
        let on_ref = actions.on_refresh.clone();
        crate::ui_metadata::ensure_game_poster_async(root.clone(), game.clone(), move || {
            (on_ref)();
        });
    }

    let trainers = crate::trainer::list_trainers(root, &game.exe);

    // ---------- Affiche + badges flottants en surimpression ----------
    let overlay = Overlay::new();
    let poster_box = build_poster_visual(root, game);
    let tooltip = match cached_meta.as_ref() {
        Some(m) if !m.short_description.is_empty() => format!(
            "{}\n\n{}\n\n(Cliquer sur la jaquette pour ouvrir la fiche détaillée)",
            game.name, m.short_description
        ),
        _ => format!(
            "{}\n{}\n\n(Cliquer sur la jaquette pour ouvrir la fiche détaillée)",
            game.name,
            game.exe.display()
        ),
    };
    poster_box.set_tooltip_text(Some(&tooltip));

    let click = GestureClick::new();
    let on_info_click = actions.on_info.clone();
    click.connect_released(move |_, _, _, _| {
        (on_info_click)();
    });
    poster_box.add_controller(click);
    overlay.set_child(Some(&poster_box));

    if is_running {
        let run_pill = Label::new(Some("● EN COURS"));
        run_pill.add_css_class("poster-badge-running");
        run_pill.set_halign(Align::Start);
        run_pill.set_valign(Align::Start);
        run_pill.set_margin_start(10);
        run_pill.set_margin_top(10);
        run_pill.set_can_target(false);
        overlay.add_overlay(&run_pill);
    } else if !trainers.is_empty() {
        let tr_pill = Label::new(Some("⚡ FLiNG"));
        tr_pill.add_css_class("poster-badge-trainer");
        tr_pill.set_halign(Align::Start);
        tr_pill.set_valign(Align::Start);
        tr_pill.set_margin_start(10);
        tr_pill.set_margin_top(10);
        tr_pill.set_can_target(false);
        overlay.add_overlay(&tr_pill);
    }

    if let Some(score) = cached_meta.as_ref().and_then(|m| m.metacritic) {
        let sc_pill = Label::new(Some(&format!("★ {score}")));
        sc_pill.add_css_class(if score >= 75 {
            "poster-badge-score-gold"
        } else {
            "poster-badge-score-mid"
        });
        sc_pill.set_halign(Align::End);
        sc_pill.set_valign(Align::Start);
        sc_pill.set_margin_end(10);
        sc_pill.set_margin_top(10);
        sc_pill.set_can_target(false);
        overlay.add_overlay(&sc_pill);
    }

    card.append(&overlay);

    // ---------- Pied de carte : titre + sous-titre + 3 boutons icônes ----------
    let footer = GtkBox::new(Orientation::Vertical, 8);
    footer.set_margin_start(12);
    footer.set_margin_end(12);
    footer.set_margin_top(10);
    footer.set_margin_bottom(12);

    let text_box = GtkBox::new(Orientation::Vertical, 2);
    let title_lbl = Label::new(Some(&game.name));
    title_lbl.set_xalign(0.0);
    title_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    title_lbl.set_max_width_chars(20);
    title_lbl.add_css_class("grid-card-title");
    title_lbl.set_tooltip_text(Some(&game.name));

    let sub_str = short_card_subtitle(cached_meta.as_ref(), game);
    let sub_lbl = Label::new(Some(&sub_str));
    sub_lbl.set_xalign(0.0);
    sub_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    sub_lbl.set_max_width_chars(24);
    sub_lbl.add_css_class("grid-card-sub");

    text_box.append(&title_lbl);
    text_box.append(&sub_lbl);
    footer.append(&text_box);

    // Sélecteurs Proton & Trainer logés dans le menu ▾ pour garder la carte pure
    let proton_paths = crate::prefix::list_proton();
    let mut proton_labels: Vec<String> = vec!["Proton : auto".to_string()];
    for p in &proton_paths {
        let label = match p.parent().and_then(|d| d.file_name()) {
            Some(n) if n != "bin" => n.to_string_lossy().into_owned(),
            _ => p.to_string_lossy().into_owned(),
        };
        proton_labels.push(label);
    }
    let proton_refs: Vec<&str> = proton_labels.iter().map(String::as_str).collect();
    let proton_combo = DropDown::from_strings(&proton_refs);
    let initial_p = game
        .proton
        .as_deref()
        .and_then(|sel| proton_paths.iter().position(|p| p.to_str() == Some(sel)))
        .map(|pos| pos as u32 + 1);
    proton_combo.set_selected(initial_p.unwrap_or(0));

    let trainer_combo: Option<DropDown> = if trainers.len() >= 2 {
        let tlabels: Vec<String> = trainers
            .iter()
            .map(|t| {
                short_trainer_label(
                    &t.file_name()
                        .map(|x| x.to_string_lossy().into_owned())
                        .unwrap_or_else(|| t.to_string_lossy().into_owned()),
                )
            })
            .collect();
        let trefs: Vec<&str> = tlabels.iter().map(String::as_str).collect();
        let tc = DropDown::from_strings(&trefs);
        let latest = crate::trainer::find_latest_trainer(root, &game.exe);
        let idx = latest
            .as_ref()
            .and_then(|l| trainers.iter().position(|t| t == l));
        tc.set_selected(idx.map(|i| i as u32).unwrap_or(0));
        Some(tc)
    } else {
        None
    };

    // Barre d'actions simplifiée : [ ▶ vert ] [ ⚡ bleu ] (ou [ ■ rouge ]) + [ ▾ ]
    let btn_row = GtkBox::new(Orientation::Horizontal, 7);

    let play_btn = Button::new();
    let play_icon = Image::from_icon_name("media-playback-start-symbolic");
    play_icon.set_pixel_size(17);
    play_btn.set_child(Some(&play_icon));
    play_btn.set_hexpand(true);
    play_btn.add_css_class("grid-btn-play-green");
    play_btn.set_tooltip_text(Some(&format!("Lancer « {} »", game.name)));
    play_btn.set_visible(!is_running);

    let wemod_btn = Button::new();
    let wemod_inner = GtkBox::new(Orientation::Horizontal, 4);
    wemod_inner.set_halign(Align::Center);
    let bolt_lbl = Label::new(Some("⚡"));
    wemod_inner.append(&bolt_lbl);
    wemod_btn.set_child(Some(&wemod_inner));
    wemod_btn.set_hexpand(true);
    wemod_btn.add_css_class("grid-btn-wemod-blue");
    wemod_btn.set_tooltip_text(Some(&format!("Lancer « {} » avec WeMod", game.name)));
    wemod_btn.set_visible(!is_running);

    let stop_btn = Button::new();
    let stop_inner = GtkBox::new(Orientation::Horizontal, 6);
    stop_inner.set_halign(Align::Center);
    let stop_icon = Image::from_icon_name("media-playback-stop-symbolic");
    stop_icon.set_pixel_size(16);
    let stop_lbl = Label::new(Some("Arrêter"));
    stop_inner.append(&stop_icon);
    stop_inner.append(&stop_lbl);
    stop_btn.set_child(Some(&stop_inner));
    stop_btn.set_hexpand(true);
    stop_btn.add_css_class("grid-btn-stop-red");
    stop_btn.set_tooltip_text(Some(&format!("Arrêter « {} »", game.name)));
    stop_btn.set_visible(is_running);

    // Petite flèche ▾ pour accéder aux options et aux choix Proton / Trainer
    let opts_btn = MenuButton::builder()
        .icon_name("pan-down-symbolic")
        .tooltip_text("Options du jeu, Proton & Trainers")
        .build();
    opts_btn.add_css_class("grid-btn-chevron");

    let pop = Popover::new();
    let pop_box = GtkBox::new(Orientation::Vertical, 5);
    pop_box.set_margin_start(8);
    pop_box.set_margin_end(8);
    pop_box.set_margin_top(8);
    pop_box.set_margin_bottom(8);

    let p_cap = Label::new(Some("Version Proton"));
    p_cap.set_xalign(0.0);
    p_cap.add_css_class("field-caption");
    pop_box.append(&p_cap);
    pop_box.append(&proton_combo);

    if let Some(ref tc) = trainer_combo {
        let t_cap = Label::new(Some("Trainer FLiNG actif"));
        t_cap.set_xalign(0.0);
        t_cap.add_css_class("field-caption");
        pop_box.append(&t_cap);
        pop_box.append(tc);
    }

    pop_box.append(&Separator::new(Orientation::Horizontal));

    let info_item = Button::with_label("ℹ Fiche & Infos");
    let edit_item = Button::with_label("✏ Modifier le jeu");
    let dl_tr_item = Button::with_label("⬇ Télécharger Trainer FLiNG");
    let find_tr_item = Button::with_label("🔎 Chercher un autre Trainer");
    let sync_item = Button::with_label("🔄 Synchro sauvegardes");
    let log_item = Button::with_label("📜 Log de lancement");
    let lopts_item = Button::with_label("🎛 Options de lancement");
    let rm_item = Button::with_label("🗑 Retirer le jeu");
    rm_item.add_css_class("destructive-action");

    for item in [
        &info_item,
        &edit_item,
        &dl_tr_item,
        &find_tr_item,
        &sync_item,
        &log_item,
        &lopts_item,
        &rm_item,
    ] {
        item.set_halign(Align::Fill);
        let p_close = pop.clone();
        item.connect_clicked(move |_| p_close.popdown());
        pop_box.append(item);
    }

    pop.set_child(Some(&pop_box));
    opts_btn.set_popover(Some(&pop));

    // Connexion des actions
    let selected_proton = {
        let pp = proton_paths.clone();
        let pc = proton_combo.clone();
        move || -> Option<PathBuf> {
            let i = pc.selected();
            if i == 0 {
                None
            } else {
                pp.get(i as usize - 1).cloned()
            }
        }
    };

    play_btn.connect_clicked({
        let get_p = selected_proton.clone();
        let tc = trainer_combo.clone();
        let trs = trainers.clone();
        let on_launch = actions.on_launch;
        move |_| {
            let sel_tr = tc
                .as_ref()
                .and_then(|c| trs.get(c.selected() as usize).cloned());
            (on_launch)(get_p(), sel_tr);
        }
    });

    wemod_btn.connect_clicked({
        let get_p = selected_proton;
        let on_wemod = actions.on_launch_wemod;
        move |btn| {
            (on_wemod)(get_p(), btn);
        }
    });

    stop_btn.connect_clicked({
        let on_stop = actions.on_stop;
        move |_| (on_stop)()
    });

    info_item.connect_clicked({
        let on_info = actions.on_info;
        move |_| (on_info)()
    });
    edit_item.connect_clicked({
        let on_edit = actions.on_edit;
        move |_| (on_edit)()
    });
    dl_tr_item.connect_clicked({
        let on_dl = actions.on_download_trainer;
        move |b| (on_dl)(b)
    });
    find_tr_item.connect_clicked({
        let on_find = actions.on_find_trainer;
        move |_| (on_find)()
    });
    sync_item.connect_clicked({
        let on_sync = actions.on_sync;
        move |_| (on_sync)()
    });
    log_item.connect_clicked({
        let on_log = actions.on_log;
        move |_| (on_log)()
    });
    lopts_item.connect_clicked({
        let on_lopts = actions.on_launch_opts;
        move |_| (on_lopts)()
    });
    rm_item.connect_clicked({
        let on_rm = actions.on_remove;
        move |_| (on_rm)()
    });

    btn_row.append(&play_btn);
    btn_row.append(&wemod_btn);
    btn_row.append(&stop_btn);
    btn_row.append(&opts_btn);
    footer.append(&btn_row);

    card.append(&footer);
    card
}
