// ============================================================================
// ui_wemod.rs — thème CSS moderne de Copy Launcher (Grille + Liste) + bannière,
//   popups de progression annulables et carte WeMod sans destruction de widgets.
// ============================================================================

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, TryRecvError};
use std::sync::{Arc, Once};
use std::time::Duration;

use gtk4::prelude::*;
use gtk4::{
    Align, ApplicationWindow, Box as GtkBox, Button, CssProvider, Label, Orientation, ProgressBar,
    Window,
};

use crate::config::AppRoot;
use crate::wemod::{self, WemodInstallEvent};

static WEMOD_INSTALLING: AtomicBool = AtomicBool::new(false);

thread_local! {
    static WEMOD_BANNER: RefCell<Option<gtk4::glib::WeakRef<GtkBox>>> = const { RefCell::new(None) };
    static ACTIVE_INSTALL_WIN: RefCell<Option<gtk4::glib::WeakRef<Window>>> = const { RefCell::new(None) };
}

const APP_CSS: &str = r#"
.toolbar-box {
    background-color: alpha(currentColor, 0.045);
    border: 1px solid alpha(currentColor, 0.10);
    border-radius: 13px;
    padding: 7px 12px;
}

.toolbar-box button {
    padding: 5px 10px;
    border-radius: 9px;
}

.subbar-box {
    padding: 1px 2px;
}

.app-title {
    font-size: 1.16em;
    font-weight: 800;
    letter-spacing: 0.15px;
}

.stats-pill {
    background-color: alpha(currentColor, 0.055);
    border: 1px solid alpha(currentColor, 0.11);
    border-radius: 999px;
    padding: 5px 12px;
    font-size: 0.86em;
    font-weight: 700;
}

.stats-pill-active {
    background-color: rgba(46, 194, 126, 0.15);
    border-color: rgba(46, 194, 126, 0.45);
    color: #26a269;
}

.filter-entry {
    border-radius: 999px;
    padding: 2px 10px;
    min-width: 100px;
}

.list-cover-wrap {
    border-radius: 8px;
    background-color: rgba(0, 0, 0, 0.22);
}

button.scale-toggle-btn {
    background-image: none;
    background-color: transparent;
    border: none;
    border-radius: 7px;
    padding: 4px 8px;
    min-width: 24px;
    font-size: 0.82em;
    font-weight: 700;
    box-shadow: none;
    opacity: 0.72;
}

button.scale-toggle-btn:hover {
    background-color: alpha(currentColor, 0.08);
    opacity: 0.95;
}

button.scale-toggle-active {
    background-color: alpha(currentColor, 0.16);
    opacity: 1.0;
}

.view-switcher {
    background-color: alpha(currentColor, 0.055);
    border: 1px solid alpha(currentColor, 0.12);
    border-radius: 11px;
    padding: 3px;
}

button.view-toggle-btn {
    background-image: none;
    background-color: transparent;
    border: none;
    border-radius: 8px;
    padding: 5px 11px;
    box-shadow: none;
    opacity: 0.72;
}

button.view-toggle-btn:hover {
    background-color: alpha(currentColor, 0.07);
    opacity: 0.95;
}

button.view-toggle-active {
    background-image: linear-gradient(180deg, #3584e4 0%, #1c68c7 100%);
    background-color: #1c71d8;
    color: #ffffff;
    opacity: 1.0;
    box-shadow: 0 2px 5px rgba(28, 113, 216, 0.28);
}

button.view-toggle-active label,
button.view-toggle-active image {
    color: #ffffff;
}

/* ==================== VUE LISTE ==================== */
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
    border-color: alpha(currentColor, 0.21);
    box-shadow: 0 4px 12px rgba(0, 0, 0, 0.11);
}

.game-card-running {
    background-color: rgba(46, 194, 126, 0.07);
    border-color: rgba(46, 194, 126, 0.50);
}

.game-card-running:hover {
    background-color: rgba(46, 194, 126, 0.11);
    border-color: rgba(46, 194, 126, 0.68);
}

.game-title {
    font-size: 1.08em;
    font-weight: 700;
}

/* ==================== VUE GRILLE (JAQUETTES) ==================== */
flowbox.games-grid {
    background-color: transparent;
}

flowbox.games-grid > flowboxchild {
    background-color: transparent;
    border: none;
    padding: 4px;
    border-radius: 14px;
}

flowbox.games-grid > flowboxchild:selected,
flowbox.games-grid > flowboxchild:focus {
    background-color: transparent;
    outline: none;
}

.grid-card {
    background-color: alpha(currentColor, 0.048);
    border: 1px solid alpha(currentColor, 0.12);
    border-radius: 13px;
    box-shadow: 0 3px 10px rgba(0, 0, 0, 0.12);
    transition: background-color 160ms ease, border-color 160ms ease, box-shadow 160ms ease;
}

.grid-card:hover {
    background-color: alpha(currentColor, 0.078);
    border-color: rgba(53, 132, 228, 0.52);
    box-shadow: 0 10px 24px rgba(0, 0, 0, 0.22);
}

.grid-card-running {
    border-color: rgba(46, 194, 126, 0.78);
    background-color: rgba(46, 194, 126, 0.08);
    box-shadow: 0 3px 10px rgba(46, 194, 126, 0.24);
}

.grid-card-running:hover {
    border-color: #2ec27e;
    box-shadow: 0 5px 14px rgba(46, 194, 126, 0.34);
}

.grid-poster-wrap {
    border-top-left-radius: 12px;
    border-top-right-radius: 12px;
    background-color: #14171f;
    border-bottom: 1px solid alpha(currentColor, 0.09);
}

.grid-poster-wrap > frame,
aspectframe.grid-poster-wrap {
    border: none;
    background-color: #14171f;
}

.grid-card-title {
    font-size: 0.93em;
    font-weight: 800;
}

.grid-card-sub {
    font-size: 0.75em;
    opacity: 0.68;
}

.poster-badge-running {
    background-image: linear-gradient(135deg, #2ec27e 0%, #1f965c 100%);
    color: #ffffff;
    border-radius: 999px;
    padding: 2px 7px;
    font-size: 0.68em;
    font-weight: 800;
    box-shadow: 0 2px 6px rgba(0, 0, 0, 0.38);
}

.poster-badge-trainer {
    background-color: rgba(18, 22, 30, 0.78);
    color: #f6f8fa;
    border: 1px solid rgba(255, 255, 255, 0.18);
    border-radius: 999px;
    padding: 2px 6px;
    font-size: 0.67em;
    font-weight: 700;
    box-shadow: 0 2px 5px rgba(0, 0, 0, 0.35);
}

.poster-badge-score-gold {
    background-color: rgba(20, 26, 22, 0.82);
    color: #57e389;
    border: 1px solid rgba(87, 227, 137, 0.45);
    border-radius: 999px;
    padding: 2px 6px;
    font-size: 0.69em;
    font-weight: 800;
    box-shadow: 0 2px 5px rgba(0, 0, 0, 0.35);
}

.poster-badge-score-mid {
    background-color: rgba(26, 24, 18, 0.82);
    color: #f8e45c;
    border: 1px solid rgba(248, 228, 92, 0.40);
    border-radius: 999px;
    padding: 2px 6px;
    font-size: 0.69em;
    font-weight: 800;
    box-shadow: 0 2px 5px rgba(0, 0, 0, 0.35);
}

.monogram-grad-0 { background-image: linear-gradient(145deg, #1e3c72 0%, #2a5298 100%); }
.monogram-grad-1 { background-image: linear-gradient(145deg, #134e5e 0%, #26a269 100%); }
.monogram-grad-2 { background-image: linear-gradient(145deg, #42275a 0%, #734b6d 100%); }
.monogram-grad-3 { background-image: linear-gradient(145deg, #2c3e50 0%, #3498db 100%); }
.monogram-grad-4 { background-image: linear-gradient(145deg, #3a1c71 0%, #d76d77 100%); }
.monogram-grad-5 { background-image: linear-gradient(145deg, #0f2027 0%, #2c5364 100%); }

.monogram-letters {
    color: rgba(255, 255, 255, 0.92);
    font-size: 2.0em;
    font-weight: 900;
    letter-spacing: 1.5px;
}

.monogram-caption {
    color: rgba(255, 255, 255, 0.75);
    font-size: 0.78em;
    font-weight: 600;
}

/* Boutons icônes simplifiés sous chaque jaquette en mode Grille (hauteur uniforme) */
button.grid-btn-play-green {
    background-image: linear-gradient(180deg, #2ec27e 0%, #20975f 100%);
    background-color: #26a269;
    color: #ffffff;
    border: 1px solid #1a7f4f;
    border-radius: 8px;
    padding: 4px 5px;
    min-width: 26px;
    min-height: 26px;
    box-shadow: 0 2px 5px rgba(38, 162, 105, 0.28);
}

button.grid-btn-play-green image,
button.grid-btn-play-green label {
    color: #ffffff;
    font-weight: 800;
}

button.grid-btn-play-green:hover {
    background-image: linear-gradient(180deg, #3ad68e 0%, #26ad6e 100%);
    box-shadow: 0 4px 10px rgba(38, 162, 105, 0.42);
}

button.grid-btn-wemod-blue {
    background-image: linear-gradient(180deg, #3584e4 0%, #1b65c2 100%);
    background-color: #1c71d8;
    color: #ffffff;
    border: 1px solid #15539e;
    border-radius: 8px;
    padding: 4px 5px;
    min-width: 26px;
    min-height: 26px;
    box-shadow: 0 2px 5px rgba(28, 113, 216, 0.28);
}

button.grid-btn-wemod-blue image,
button.grid-btn-wemod-blue label {
    color: #ffffff;
    font-weight: 800;
}

button.grid-btn-wemod-blue:hover {
    background-image: linear-gradient(180deg, #4b96f1 0%, #2273d8 100%);
    box-shadow: 0 4px 10px rgba(28, 113, 216, 0.42);
}

button.grid-btn-stop-red {
    background-image: linear-gradient(180deg, #e01b24 0%, #b5131b 100%);
    background-color: #c01c28;
    color: #ffffff;
    border: 1px solid #961016;
    border-radius: 8px;
    padding: 4px 5px;
    min-width: 26px;
    min-height: 26px;
    box-shadow: 0 2px 5px rgba(192, 28, 40, 0.28);
}

button.grid-btn-stop-red image,
button.grid-btn-stop-red label {
    color: #ffffff;
    font-weight: 800;
}

button.grid-btn-stop-red:hover {
    background-image: linear-gradient(180deg, #ef363e 0%, #c91922 100%);
}

menubutton.grid-btn-chevron > button {
    border-radius: 8px;
    padding: 4px 5px;
    min-width: 26px;
    min-height: 26px;
    background-color: alpha(currentColor, 0.06);
    border: 1px solid alpha(currentColor, 0.14);
}

menubutton.grid-btn-chevron > button:hover {
    background-color: alpha(currentColor, 0.12);
}

.empty-hero {
    background-color: alpha(currentColor, 0.035);
    border: 1px dashed alpha(currentColor, 0.18);
    border-radius: 18px;
    padding: 36px 28px;
}

/* ==================== BOUTONS COMMUNS & WEMOD ==================== */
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

button.btn-launch-green label,
button.btn-launch-green image {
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

button.btn-wemod-blue label,
button.btn-wemod-blue image {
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

button.btn-stop-red label,
button.btn-stop-red image {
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
    padding: 8px 12px;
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
    let banner = GtkBox::new(Orientation::Horizontal, 10);
    banner.set_widget_name("wemod-banner");
    banner.add_css_class("wemod-banner");
    banner.set_visible(!wemod::is_installed(root));

    let warn_icon = gtk4::Image::from_icon_name("dialog-information-symbolic");
    warn_icon.set_pixel_size(18);
    warn_icon.set_valign(Align::Center);

    let text_col = GtkBox::new(Orientation::Vertical, 1);
    text_col.set_hexpand(true);
    text_col.set_valign(Align::Center);

    let title = Label::new(Some("WeMod n'est pas encore installé"));
    title.set_xalign(0.0);
    title.set_wrap(true);
    title.add_css_class("wemod-banner-title");

    let sub = Label::new(Some(
        "Installez WeMod en un clic pour activer le bouton bleu sur vos jeux (désinstallation dans « Dépendances »).",
    ));
    sub.set_xalign(0.0);
    sub.set_wrap(true);
    sub.add_css_class("dim-label");

    text_col.append(&title);
    text_col.append(&sub);

    let install_btn = Button::new();
    let ib_row = GtkBox::new(Orientation::Horizontal, 6);
    ib_row.set_halign(Align::Center);
    let ib_icon = gtk4::Image::from_icon_name("folder-download-symbolic");
    ib_icon.set_pixel_size(15);
    ib_row.append(&ib_icon);
    ib_row.append(&Label::new(Some("Installer WeMod")));
    install_btn.set_child(Some(&ib_row));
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

    banner.append(&warn_icon);
    banner.append(&text_col);
    banner.append(&install_btn);

    let weak = banner.downgrade();
    WEMOD_BANNER.with(|slot| {
        *slot.borrow_mut() = Some(weak);
    });

    banner
}

/// Met immédiatement à jour la visibilité de la bannière WeMod principale.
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

/// Synchronise la visibilité de la bannière `wemod-banner` présente dans le conteneur principal.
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

/// Dialogue d'avertissement affiché quand l'utilisateur clique sur le bouton bleu WeMod
/// alors que WeMod n'est pas encore installé.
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
        "Astuce : une fois installé, vous retrouverez son emplacement exact et l'option de désinstallation dans « ⚙ Dépendances ».",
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
            let p_clone = parent_opt.clone();
            let r_clone = r.clone();
            let st_clone = st.clone();
            let cb_clone = cb.clone();
            let after_clone = after.clone();
            gtk4::glib::idle_add_local_once(move || {
                open_wemod_install_popup(
                    p_clone.as_ref(),
                    &r_clone,
                    &st_clone,
                    cb_clone,
                    after_clone,
                );
            });
        }
    });

    actions.append(&cancel_btn);
    actions.append(&install_btn);
    content.append(&actions);

    win.set_child(Some(&content));
    win.present();
}

/// Popup modale d'installation de WeMod avec barre de progression en temps réel,
/// protection anti-double lancement et bouton d'annulation propre.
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

    // Garde-fou anti-double installation concurrente
    if WEMOD_INSTALLING
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        ACTIVE_INSTALL_WIN.with(|slot| {
            if let Some(weak) = slot.borrow().as_ref()
                && let Some(existing) = weak.upgrade()
            {
                existing.present();
            }
        });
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

    ACTIVE_INSTALL_WIN.with(|slot| {
        *slot.borrow_mut() = Some(win.downgrade());
    });

    let cancel_flag = Arc::new(AtomicBool::new(false));
    let busy = Rc::new(Cell::new(true));
    let closed = Rc::new(Cell::new(false));

    win.connect_close_request({
        let busy = busy.clone();
        let closed = closed.clone();
        let cancel_flag = cancel_flag.clone();
        move |_| {
            if busy.get() {
                // Un clic sur la croix pendant le téléchargement déclenche une annulation propre
                cancel_flag.store(true, Ordering::Relaxed);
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
    pb.set_pulse_step(0.06);
    pb.set_fraction(0.01);
    pb.set_text(Some("1 %"));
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

    let cancel_btn = Button::with_label("Annuler");
    cancel_btn.connect_clicked({
        let cf = cancel_flag.clone();
        let st = stage_lbl.clone();
        move |btn| {
            btn.set_sensitive(false);
            btn.set_label("Annulation…");
            st.set_label("Annulation en cours…");
            cf.store(true, Ordering::Relaxed);
        }
    });

    let close_btn = Button::with_label("✓ Terminer");
    close_btn.add_css_class("btn-launch-green");
    close_btn.set_visible(false);

    let finalized = Rc::new(Cell::new(false));
    let finish_and_notify: Rc<dyn Fn()> = {
        let w = win.clone();
        let closed = closed.clone();
        let finalized = finalized.clone();
        let cb = on_changed.clone();
        let after = after_install.clone();
        let r_done = root.clone();
        Rc::new(move || {
            if finalized.replace(true) {
                return;
            }
            if !closed.get() {
                closed.set(true);
                w.close();
            }
            let cb2 = cb.clone();
            let after2 = after.clone();
            let r2 = r_done.clone();
            // Notifie les fenêtres parentes APRÈS la fermeture de la modale enfant
            gtk4::glib::idle_add_local_once(move || {
                sync_wemod_banner(&r2);
                (cb2)();
                if let Some(run_after) = &after2 {
                    (run_after)();
                }
            });
        })
    };

    close_btn.connect_clicked({
        let fin = finish_and_notify.clone();
        move |_| (fin)()
    });

    actions.append(&cancel_btn);
    actions.append(&close_btn);
    content.append(&actions);

    win.set_child(Some(&content));
    win.present();

    status.set_label("Installation de WeMod en cours…");

    let (tx, rx) = mpsc::channel::<WemodInstallEvent>();
    let root_thread = root.clone();
    let cancel_thread = cancel_flag.clone();
    std::thread::spawn(move || {
        wemod::install_with_progress(&root_thread, tx, cancel_thread);
    });

    let rx = Rc::new(RefCell::new(rx));
    let st_c = status.clone();
    let win_c = win.clone();
    let closed_c = closed.clone();
    let root_done = root.clone();
    let fin_c = finish_and_notify.clone();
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
                    WEMOD_INSTALLING.store(false, Ordering::SeqCst);
                    busy.set(false);
                    cancel_btn.set_visible(false);
                    close_btn.set_visible(true);
                    pb.set_fraction(1.0);
                    pb.set_text(Some("100 %"));
                    stage_lbl.set_label("✓ WeMod a été installé avec succès !");
                    detail_lbl.set_label(&format!("Installé dans : {}", exe_path.display()));
                    st_c.set_label(&format!("WeMod installé ✓ ({})", exe_path.display()));
                    sync_wemod_banner(&root_done);

                    let fin_auto = fin_c.clone();
                    gtk4::glib::timeout_add_local(Duration::from_millis(700), move || {
                        (fin_auto)();
                        gtk4::glib::ControlFlow::Break
                    });
                    return gtk4::glib::ControlFlow::Break;
                }
                Ok(WemodInstallEvent::Finished(Err(err))) => {
                    WEMOD_INSTALLING.store(false, Ordering::SeqCst);
                    busy.set(false);
                    if cancel_flag.load(Ordering::Relaxed) {
                        st_c.set_label("Installation de WeMod annulée.");
                        if !closed_c.get() {
                            closed_c.set(true);
                            win_c.close();
                        }
                    } else {
                        stage_lbl.set_label("⚠ Échec de l'installation de WeMod");
                        err_lbl.set_label(&format!("Détail : {err}"));
                        err_lbl.set_visible(true);
                        st_c.set_label(&format!("Installation de WeMod : échec — {err}"));
                        cancel_btn.set_visible(false);
                        close_btn.set_label("Fermer");
                        close_btn.remove_css_class("btn-launch-green");
                        close_btn.set_visible(true);
                    }
                    return gtk4::glib::ControlFlow::Break;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    WEMOD_INSTALLING.store(false, Ordering::SeqCst);
                    busy.set(false);
                    cancel_btn.set_visible(false);
                    close_btn.set_label("Fermer");
                    close_btn.set_visible(true);
                    return gtk4::glib::ControlFlow::Break;
                }
            }
        }
        gtk4::glib::ControlFlow::Continue
    });
}

/// Section dédiée à WeMod dans la fenêtre « Dépendances » : met à jour ses
/// widgets sur place sans jamais détruire de bouton focalisé dans la modale.
pub fn build_deps_wemod_section(
    deps_win: &Window,
    root: &AppRoot,
    status: &Label,
    on_changed: Rc<dyn Fn()>,
) -> GtkBox {
    let container = GtkBox::new(Orientation::Vertical, 8);
    container.add_css_class("deps-card");

    let top = GtkBox::new(Orientation::Horizontal, 12);
    let info_col = GtkBox::new(Orientation::Vertical, 4);
    info_col.set_hexpand(true);

    let title_lbl = Label::new(None);
    title_lbl.set_xalign(0.0);

    let loc_lbl = Label::new(None);
    loc_lbl.set_xalign(0.0);
    loc_lbl.set_wrap(true);
    loc_lbl.set_selectable(true);
    loc_lbl.add_css_class("dim-label");

    info_col.append(&title_lbl);
    info_col.append(&loc_lbl);

    let inst_btn = Button::with_label("⬇ Installer WeMod");
    inst_btn.add_css_class("btn-wemod-blue");
    inst_btn.set_valign(Align::Center);

    let uninst_btn = Button::with_label("🗑 Désinstaller WeMod");
    uninst_btn.add_css_class("destructive-action");
    uninst_btn.set_valign(Align::Center);
    uninst_btn.set_tooltip_text(Some(
        "Supprime WeMod, ses fichiers binaires et ses données de session",
    ));

    top.append(&info_col);
    top.append(&inst_btn);
    top.append(&uninst_btn);
    container.append(&top);

    let refresh_card: Rc<dyn Fn()> = {
        let r = root.clone();
        let tl = title_lbl.clone();
        let ll = loc_lbl.clone();
        let ib = inst_btn.clone();
        let ub = uninst_btn.clone();
        Rc::new(move || {
            if wemod::is_installed(&r) {
                let exe = wemod::pick_exe(&r);
                tl.set_label("✓ WeMod est installé");
                tl.remove_css_class("wemod-warn-title");
                tl.add_css_class("wemod-ok-title");
                ll.set_label(&format!("Emplacement : {}", exe.display()));
                ll.add_css_class("monospace");
                ib.set_visible(false);
                ub.set_visible(true);
                ub.set_sensitive(true);
            } else {
                tl.set_label("⚠ WeMod n'est pas installé");
                tl.remove_css_class("wemod-ok-title");
                tl.add_css_class("wemod-warn-title");
                ll.set_label(&format!(
                    "Dossier d'installation prévu : {}",
                    wemod::wemod_bin(&r).display()
                ));
                ll.remove_css_class("monospace");
                ub.set_visible(false);
                ib.set_visible(true);
                ib.set_sensitive(true);
            }
        })
    };

    (refresh_card)();

    uninst_btn.connect_clicked({
        let r = root.clone();
        let st = status.clone();
        let cb = on_changed.clone();
        let rc = refresh_card.clone();
        move |btn| {
            btn.set_sensitive(false);
            match wemod::uninstall(&r) {
                Ok(()) => {
                    st.set_label("WeMod a été désinstallé.");
                    sync_wemod_banner(&r);
                    (rc)();
                    (cb)();
                }
                Err(e) => {
                    btn.set_sensitive(true);
                    st.set_label(&format!("Désinstallation de WeMod : échec — {e:#}"));
                }
            }
        }
    });

    inst_btn.connect_clicked({
        let dw = deps_win.clone();
        let r = root.clone();
        let st = status.clone();
        let cb = on_changed.clone();
        let rc = refresh_card.clone();
        move |_| {
            let cb2 = cb.clone();
            let rc2 = rc.clone();
            let refresh_both: Rc<dyn Fn()> = Rc::new(move || {
                (rc2)();
                (cb2)();
            });
            open_wemod_install_popup(Some(&dw), &r, &st, refresh_both, None);
        }
    });

    container
}
