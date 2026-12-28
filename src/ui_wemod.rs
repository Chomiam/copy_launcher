// ============================================================================
// ui_wemod.rs — thème CSS moderne de Copy Launcher + bannière, popups de
//   progression et carte de gestion WeMod dans « Dépendances ».
// ============================================================================

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Once;
use std::sync::mpsc::{self, TryRecvError};
use std::time::Duration;

use gtk4::prelude::*;
use gtk4::{
    Align, ApplicationWindow, Box as GtkBox, Button, CssProvider, Label, Orientation, ProgressBar,
    Window,
};

use crate::config::AppRoot;
use crate::wemod::{self, WemodInstallEvent};

thread_local! {
    static WEMOD_BANNER: RefCell<Option<gtk4::glib::WeakRef<GtkBox>>> = const { RefCell::new(None) };
}

const APP_CSS: &str = r#"
.toolbar-box {
    background-color: alpha(currentColor, 0.04);
    border: 1px solid alpha(currentColor, 0.10);
    border-radius: 14px;
    padding: 10px 14px;
}

.app-title {
    font-size: 1.22em;
    font-weight: 800;
    letter-spacing: 0.2px;
}

list.games-list {
    background-color: transparent;
}

list.games-list > row {
    background-color: transparent;
    border: none;
    padding: 4px 2px;
}

list.games-list > row:hover,
list.games-list > row:active,
list.games-list > row:selected {
    background-color: transparent;
}

.game-card {
    background-color: alpha(currentColor, 0.042);
    border: 1px solid alpha(currentColor, 0.11);
    border-radius: 14px;
    padding: 10px 14px;
    transition: background-color 140ms ease, border-color 140ms ease, box-shadow 140ms ease;
}

.game-card:hover {
    background-color: alpha(currentColor, 0.068);
    border-color: alpha(currentColor, 0.20);
    box-shadow: 0 3px 10px rgba(0, 0, 0, 0.10);
}

.game-card-running {
    background-color: rgba(46, 194, 126, 0.07);
    border-color: rgba(46, 194, 126, 0.48);
}

.game-card-running:hover {
    background-color: rgba(46, 194, 126, 0.11);
    border-color: rgba(46, 194, 126, 0.65);
}

.game-title {
    font-size: 1.08em;
    font-weight: 700;
}

.field-caption {
    font-size: 0.80em;
    font-weight: 600;
    opacity: 0.72;
}

.badge-running {
    background-color: rgba(46, 194, 126, 0.18);
    color: #26a269;
    border: 1px solid rgba(46, 194, 126, 0.45);
    border-radius: 999px;
    padding: 5px 11px;
    font-size: 0.86em;
    font-weight: 700;
}

button.btn-launch-green {
    background-image: linear-gradient(180deg, #2ec27e 0%, #219a61 100%);
    background-color: #26a269;
    color: #ffffff;
    border: 1px solid #1b8352;
    border-radius: 10px;
    padding: 6px 15px;
    font-weight: 700;
    box-shadow: 0 2px 5px rgba(38, 162, 105, 0.26);
}

button.btn-launch-green label {
    color: #ffffff;
    font-weight: 700;
}

button.btn-launch-green:hover {
    background-image: linear-gradient(180deg, #37d18a 0%, #26ad6e 100%);
    background-color: #2ec27e;
    box-shadow: 0 3px 8px rgba(38, 162, 105, 0.36);
}

button.btn-launch-green:active {
    background-image: linear-gradient(180deg, #1e8b57 0%, #19774a 100%);
}

button.btn-wemod-blue {
    background-image: linear-gradient(180deg, #3584e4 0%, #1b66c4 100%);
    background-color: #1c71d8;
    color: #ffffff;
    border: 1px solid #1656a6;
    border-radius: 10px;
    padding: 6px 14px;
    font-weight: 700;
    box-shadow: 0 2px 5px rgba(28, 113, 216, 0.26);
}

button.btn-wemod-blue label {
    color: #ffffff;
    font-weight: 700;
}

button.btn-wemod-blue:hover {
    background-image: linear-gradient(180deg, #4994ef 0%, #2273d8 100%);
    background-color: #3584e4;
    box-shadow: 0 3px 8px rgba(28, 113, 216, 0.36);
}

button.btn-wemod-blue:active {
    background-image: linear-gradient(180deg, #175cb3 0%, #134d96 100%);
}

button.btn-stop-red {
    background-image: linear-gradient(180deg, #e01b24 0%, #b7141c 100%);
    background-color: #c01c28;
    color: #ffffff;
    border: 1px solid #991017;
    border-radius: 10px;
    padding: 6px 15px;
    font-weight: 700;
    box-shadow: 0 2px 5px rgba(192, 28, 40, 0.28);
}

button.btn-stop-red label {
    color: #ffffff;
    font-weight: 700;
}

button.btn-stop-red:hover {
    background-image: linear-gradient(180deg, #ed333b 0%, #c81922 100%);
    background-color: #e01b24;
    box-shadow: 0 3px 8px rgba(224, 27, 36, 0.38);
}

button.btn-stop-red:active {
    background-image: linear-gradient(180deg, #a31219 0%, #8b0e14 100%);
}

.wemod-banner {
    background-color: rgba(28, 113, 216, 0.09);
    border: 1px solid rgba(53, 132, 228, 0.38);
    border-radius: 12px;
    padding: 10px 14px;
}

.wemod-banner-title {
    font-weight: 700;
}

.deps-card {
    background-color: alpha(currentColor, 0.045);
    border: 1px solid alpha(currentColor, 0.13);
    border-radius: 12px;
    padding: 12px 14px;
}

.wemod-ok-title {
    color: #26a269;
    font-weight: 700;
}

.wemod-warn-title {
    color: #e5a50a;
    font-weight: 700;
}

.status-bar {
    background-color: alpha(currentColor, 0.035);
    border-radius: 10px;
    padding: 6px 12px;
}

progressbar.wemod-progress > trough {
    min-height: 12px;
    border-radius: 999px;
}

progressbar.wemod-progress > trough > progress {
    min-height: 12px;
    border-radius: 999px;
    background-image: linear-gradient(90deg, #3584e4 0%, #2ec27e 100%);
}
"#;

/// Charge une seule fois la feuille de style CSS de Copy Launcher sur l'écran GTK4.
pub fn install_app_css() {
    static INIT: Once = Once::new();
    INIT.call_once(|| {
        if let Some(display) = gtk4::gdk::Display::default() {
            let provider = CssProvider::new();
            provider.load_from_data(APP_CSS);
            gtk4::style_context_add_provider_for_display(
                &display,
                &provider,
                gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
        }
    });
}

/// Bannière d'avertissement affichée sous la barre d'outils uniquement lorsque
/// WeMod n'est pas encore installé. Disparaît automatiquement dès l'installation.
pub fn build_wemod_banner(
    parent: &ApplicationWindow,
    root: &AppRoot,
    status: &Label,
    on_changed: Rc<dyn Fn()>,
) -> GtkBox {
    let banner = GtkBox::new(Orientation::Horizontal, 12);
    banner.set_widget_name("wemod-banner");
    banner.add_css_class("wemod-banner");
    banner.set_visible(!wemod::is_installed(root));

    let text_col = GtkBox::new(Orientation::Vertical, 2);
    text_col.set_hexpand(true);
    text_col.set_valign(Align::Center);

    let title = Label::new(Some("⚠ WeMod n'est pas encore installé"));
    title.set_xalign(0.0);
    title.set_wrap(true);
    title.add_css_class("wemod-banner-title");

    let sub = Label::new(Some(
        "Pour utiliser le bouton bleu « Lancer avec WeMod » sur vos jeux, installez WeMod en un clic (vous pourrez aussi le gérer ou le désinstaller dans « Dépendances »).",
    ));
    sub.set_xalign(0.0);
    sub.set_wrap(true);
    sub.add_css_class("dim-label");

    text_col.append(&title);
    text_col.append(&sub);

    let install_btn = Button::with_label("⬇ Installer WeMod");
    install_btn.add_css_class("btn-wemod-blue");
    install_btn.set_valign(Align::Center);
    install_btn.set_tooltip_text(Some(
        "Télécharger et installer WeMod avec suivi de progression (~260 Mo)",
    ));

    install_btn.connect_clicked({
        let p = parent.clone();
        let r = root.clone();
        let st = status.clone();
        let cb = on_changed.clone();
        move |_| {
            open_wemod_install_popup(Some(p.upcast_ref::<Window>()), &r, &st, cb.clone(), None);
        }
    });

    banner.append(&text_col);
    banner.append(&install_btn);

    let weak = banner.downgrade();
    WEMOD_BANNER.with(|slot| {
        *slot.borrow_mut() = Some(weak);
    });

    banner
}

/// Met immédiatement à jour la visibilité de la bannière WeMod principale
/// (masquée dès que WeMod est installé, réaffichée s'il est désinstallé).
pub fn sync_wemod_banner(root: &AppRoot) {
    let should_show = !wemod::is_installed(root);
    WEMOD_BANNER.with(|slot| {
        if let Some(weak) = slot.borrow().as_ref()
            && let Some(banner) = weak.upgrade()
        {
            banner.set_visible(should_show);
        }
    });
}

/// Synchronise la visibilité de la bannière `wemod-banner` présente dans le
/// conteneur principal à partir de l'état réel de `wemod::is_installed(root)`.
/// Parcourt tous les ancêtres (car `ScrolledWindow` intercale un `GtkViewport`).
pub fn sync_banner_from_list(list: &gtk4::ListBox, root: &AppRoot) {
    sync_wemod_banner(root);
    let should_show = !wemod::is_installed(root);
    let mut anc = list.parent();
    while let Some(container) = anc {
        let mut child = container.first_child();
        while let Some(w) = child {
            if w.widget_name() == "wemod-banner" {
                w.set_visible(should_show);
                return;
            }
            child = w.next_sibling();
        }
        anc = container.parent();
    }
}

/// Dialogue d'avertissement affiché quand l'utilisateur clique sur
/// « Lancer avec WeMod » alors que WeMod n'est pas installé.
pub fn open_wemod_missing_dialog(
    parent: Option<&Window>,
    root: &AppRoot,
    game_name: &str,
    status: &Label,
    on_changed: Rc<dyn Fn()>,
    on_launch_after: Option<Rc<dyn Fn()>>,
) {
    let win = Window::builder()
        .title("WeMod requis")
        .modal(true)
        .default_width(500)
        .resizable(false)
        .build();
    if let Some(p) = parent {
        win.set_transient_for(Some(p));
    }

    let content = GtkBox::new(Orientation::Vertical, 12);
    content.set_margin_start(20);
    content.set_margin_end(20);
    content.set_margin_top(18);
    content.set_margin_bottom(18);

    let header = Label::new(Some("⚠ WeMod n'est pas installé"));
    header.set_xalign(0.0);
    header.set_wrap(true);
    header.add_css_class("title-3");
    content.append(&header);

    let msg = Label::new(Some(&format!(
        "WeMod n'est pas encore installé dans Copy Launcher.\n\n\
         Installez-le maintenant (~260 Mo) pour pouvoir lancer « {} » avec ses trainers interactifs WeMod.",
        game_name
    )));
    msg.set_xalign(0.0);
    msg.set_wrap(true);
    content.append(&msg);

    let note = Label::new(Some(
        "Astuce : une fois installé, vous retrouverez son emplacement exact et l'option de désinstallation dans le bouton « Dépendances ».",
    ));
    note.set_xalign(0.0);
    note.set_wrap(true);
    note.add_css_class("dim-label");
    content.append(&note);

    let actions = GtkBox::new(Orientation::Horizontal, 10);
    actions.set_halign(Align::End);
    actions.set_margin_top(6);

    let cancel_btn = Button::with_label("Plus tard");
    cancel_btn.connect_clicked({
        let w = win.clone();
        move |_| w.close()
    });

    let install_btn = Button::with_label("⬇ Installer WeMod");
    install_btn.add_css_class("btn-wemod-blue");
    install_btn.connect_clicked({
        let w = win.clone();
        let parent_opt = parent.cloned();
        let r = root.clone();
        let st = status.clone();
        let cb = on_changed.clone();
        let after = on_launch_after.clone();
        move |_| {
            w.close();
            open_wemod_install_popup(parent_opt.as_ref(), &r, &st, cb.clone(), after.clone());
        }
    });

    actions.append(&cancel_btn);
    actions.append(&install_btn);
    content.append(&actions);

    win.set_child(Some(&content));
    win.present();
}

/// Popup modale d'installation de WeMod avec barre de progression en temps réel
/// (Mo téléchargés / Mo totaux, pourcentage, extraction et configuration).
pub fn open_wemod_install_popup(
    parent: Option<&Window>,
    root: &AppRoot,
    status: &Label,
    on_changed: Rc<dyn Fn()>,
    after_install: Option<Rc<dyn Fn()>>,
) {
    if wemod::is_installed(root) {
        status.set_label(&format!(
            "WeMod est déjà installé : {}",
            wemod::pick_exe(root).display()
        ));
        sync_wemod_banner(root);
        (on_changed)();
        return;
    }

    let win = Window::builder()
        .title("Installation de WeMod")
        .modal(true)
        .default_width(540)
        .resizable(false)
        .build();
    if let Some(p) = parent {
        win.set_transient_for(Some(p));
    }

    let busy = Rc::new(Cell::new(true));
    let closed = Rc::new(Cell::new(false));
    win.connect_close_request({
        let busy = busy.clone();
        let closed = closed.clone();
        move |_| {
            if busy.get() {
                gtk4::glib::Propagation::Stop
            } else {
                closed.set(true);
                gtk4::glib::Propagation::Proceed
            }
        }
    });

    let content = GtkBox::new(Orientation::Vertical, 12);
    content.set_margin_start(22);
    content.set_margin_end(22);
    content.set_margin_top(20);
    content.set_margin_bottom(20);

    let header = Label::new(Some("⬇ Installation de WeMod"));
    header.set_xalign(0.0);
    header.add_css_class("title-3");
    content.append(&header);

    let subtitle = Label::new(Some(&format!(
        "Destination : {}",
        wemod::wemod_bin(root).display()
    )));
    subtitle.set_xalign(0.0);
    subtitle.set_wrap(true);
    subtitle.add_css_class("dim-label");
    content.append(&subtitle);

    let card = GtkBox::new(Orientation::Vertical, 8);
    card.add_css_class("deps-card");

    let stage_lbl = Label::new(Some("Initialisation du téléchargement…"));
    stage_lbl.set_xalign(0.0);
    stage_lbl.set_wrap(true);

    let pb = ProgressBar::new();
    pb.set_show_text(true);
    pb.set_pulse_step(0.07);
    pb.set_fraction(0.01);
    pb.set_text(Some("0 %"));
    pb.add_css_class("wemod-progress");

    let detail_lbl = Label::new(Some("Connexion au serveur officiel WeMod…"));
    detail_lbl.set_xalign(0.0);
    detail_lbl.set_wrap(true);
    detail_lbl.add_css_class("dim-label");
    detail_lbl.add_css_class("monospace");

    card.append(&stage_lbl);
    card.append(&pb);
    card.append(&detail_lbl);
    content.append(&card);

    let err_lbl = Label::new(None);
    err_lbl.set_xalign(0.0);
    err_lbl.set_wrap(true);
    err_lbl.set_selectable(true);
    err_lbl.set_visible(false);
    content.append(&err_lbl);

    let actions = GtkBox::new(Orientation::Horizontal, 10);
    actions.set_halign(Align::End);

    let close_btn = Button::with_label("Installation en cours…");
    close_btn.set_sensitive(false);
    close_btn.connect_clicked({
        let w = win.clone();
        let closed = closed.clone();
        move |_| {
            closed.set(true);
            w.close();
        }
    });
    actions.append(&close_btn);
    content.append(&actions);

    win.set_child(Some(&content));
    win.present();

    status.set_label("Installation de WeMod en cours…");

    let (tx, rx) = mpsc::channel::<WemodInstallEvent>();
    let root_thread = root.clone();
    std::thread::spawn(move || {
        wemod::install_with_progress(&root_thread, tx);
    });

    let rx = Rc::new(RefCell::new(rx));
    let st_c = status.clone();
    let win_c = win.clone();
    let root_done = root.clone();
    gtk4::glib::timeout_add_local(Duration::from_millis(80), move || {
        loop {
            match rx.borrow_mut().try_recv() {
                Ok(WemodInstallEvent::Progress {
                    stage,
                    fraction,
                    detail,
                }) => {
                    stage_lbl.set_label(&stage);
                    if !detail.is_empty() {
                        detail_lbl.set_label(&detail);
                    }
                    match fraction {
                        Some(f) => {
                            let clamped = f.clamp(0.0, 1.0);
                            pb.set_fraction(clamped);
                            pb.set_text(Some(&format!("{} %", (clamped * 100.0).round() as u32)));
                        }
                        None => {
                            pb.set_text(None);
                            pb.pulse();
                        }
                    }
                }
                Ok(WemodInstallEvent::Finished(Ok(exe_path))) => {
                    busy.set(false);
                    pb.set_fraction(1.0);
                    pb.set_text(Some("100 %"));
                    stage_lbl.set_label("✓ WeMod a été installé avec succès !");
                    detail_lbl.set_label(&format!("Installé dans : {}", exe_path.display()));
                    st_c.set_label(&format!("WeMod installé ✓ ({})", exe_path.display()));
                    close_btn.set_label("✓ Terminer");
                    close_btn.add_css_class("btn-launch-green");
                    close_btn.set_sensitive(true);
                    sync_wemod_banner(&root_done);
                    (on_changed)();

                    let w_auto = win_c.clone();
                    let closed_auto = closed.clone();
                    let after_cb = after_install.clone();
                    gtk4::glib::timeout_add_local(Duration::from_millis(850), move || {
                        if !closed_auto.get() {
                            closed_auto.set(true);
                            w_auto.close();
                        }
                        if let Some(run_after) = &after_cb {
                            (run_after)();
                        }
                        gtk4::glib::ControlFlow::Break
                    });
                    return gtk4::glib::ControlFlow::Break;
                }
                Ok(WemodInstallEvent::Finished(Err(err))) => {
                    busy.set(false);
                    stage_lbl.set_label("⚠ Échec de l'installation de WeMod");
                    err_lbl.set_label(&format!("Détail : {err}"));
                    err_lbl.set_visible(true);
                    st_c.set_label(&format!("Installation de WeMod : échec — {err}"));
                    close_btn.set_label("Fermer");
                    close_btn.set_sensitive(true);
                    return gtk4::glib::ControlFlow::Break;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    busy.set(false);
                    close_btn.set_label("Fermer");
                    close_btn.set_sensitive(true);
                    return gtk4::glib::ControlFlow::Break;
                }
            }
        }
        gtk4::glib::ControlFlow::Continue
    });
}

/// Section dédiée à WeMod dans la fenêtre « Dépendances » : affiche clairement
/// si WeMod est installé et à quel endroit exact, avec bouton de désinstallation
/// (ou d'installation avec barre de progression s'il est absent).
pub fn build_deps_wemod_section(
    deps_win: &Window,
    root: &AppRoot,
    status: &Label,
    on_changed: Rc<dyn Fn()>,
) -> GtkBox {
    let container = GtkBox::new(Orientation::Vertical, 8);
    container.add_css_class("deps-card");

    fn populate(
        container: &GtkBox,
        deps_win: &Window,
        root: &AppRoot,
        status: &Label,
        on_changed: &Rc<dyn Fn()>,
    ) {
        while let Some(child) = container.first_child() {
            container.remove(&child);
        }

        let top = GtkBox::new(Orientation::Horizontal, 10);
        let info_col = GtkBox::new(Orientation::Vertical, 4);
        info_col.set_hexpand(true);

        if wemod::is_installed(root) {
            let exe = wemod::pick_exe(root);
            let title = Label::new(Some("✓ WeMod est installé"));
            title.set_xalign(0.0);
            title.add_css_class("wemod-ok-title");

            let loc = Label::new(Some(&format!("Emplacement : {}", exe.display())));
            loc.set_xalign(0.0);
            loc.set_wrap(true);
            loc.set_selectable(true);
            loc.add_css_class("monospace");
            loc.add_css_class("dim-label");

            info_col.append(&title);
            info_col.append(&loc);

            let uninst_btn = Button::with_label("🗑 Désinstaller WeMod");
            uninst_btn.add_css_class("destructive-action");
            uninst_btn.set_valign(Align::Center);
            uninst_btn.set_tooltip_text(Some(
                "Supprime WeMod, ses fichiers binaires et ses données de session",
            ));

            uninst_btn.connect_clicked({
                let c = container.clone();
                let dw = deps_win.clone();
                let r = root.clone();
                let st = status.clone();
                let cb = on_changed.clone();
                move |btn| {
                    btn.set_sensitive(false);
                    match wemod::uninstall(&r) {
                        Ok(()) => {
                            st.set_label("WeMod a été désinstallé.");
                            sync_wemod_banner(&r);
                            (cb)();
                            let (c2, dw2, r2, st2, cb2) =
                                (c.clone(), dw.clone(), r.clone(), st.clone(), cb.clone());
                            // Décale la reconstruction hors du handler clicked pour ne pas
                            // détruire `uninst_btn` pendant le dispatch GTK du clic.
                            gtk4::glib::idle_add_local_once(move || {
                                populate(&c2, &dw2, &r2, &st2, &cb2);
                            });
                        }
                        Err(e) => {
                            btn.set_sensitive(true);
                            st.set_label(&format!("Désinstallation de WeMod : échec — {e:#}"));
                        }
                    }
                }
            });

            top.append(&info_col);
            top.append(&uninst_btn);
        } else {
            let title = Label::new(Some("⚠ WeMod n'est pas installé"));
            title.set_xalign(0.0);
            title.add_css_class("wemod-warn-title");

            let loc = Label::new(Some(&format!(
                "Dossier d'installation prévu : {}",
                wemod::wemod_bin(root).display()
            )));
            loc.set_xalign(0.0);
            loc.set_wrap(true);
            loc.set_selectable(true);
            loc.add_css_class("dim-label");

            info_col.append(&title);
            info_col.append(&loc);

            let inst_btn = Button::with_label("⬇ Installer WeMod");
            inst_btn.add_css_class("btn-wemod-blue");
            inst_btn.set_valign(Align::Center);

            inst_btn.connect_clicked({
                let c = container.clone();
                let dw = deps_win.clone();
                let r = root.clone();
                let st = status.clone();
                let cb = on_changed.clone();
                move |_| {
                    let c2 = c.clone();
                    let dw2 = dw.clone();
                    let r2 = r.clone();
                    let st2 = st.clone();
                    let cb2 = cb.clone();
                    let refresh_both: Rc<dyn Fn()> = Rc::new(move || {
                        (cb2)();
                        populate(&c2, &dw2, &r2, &st2, &cb2);
                    });
                    open_wemod_install_popup(Some(&dw), &r, &st, refresh_both, None);
                }
            });

            top.append(&info_col);
            top.append(&inst_btn);
        }

        container.append(&top);
    }

    populate(&container, deps_win, root, status, &on_changed);
    container
}
