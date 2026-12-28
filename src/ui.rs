// ============================================================================
// ui.rs — interface GTK4 moderne (gtk-rs)
//   Fenêtre : liste des jeux + boutons d'action, thème sombre CSS intégré,
//   dialogue d'ajout de jeu (.exe), téléchargement automatique du trainer
//   FLiNG depuis flingtrainer.us à l'ajout, lancement du trainer en même
//   temps que le jeu, vérification/installation des dépendances.
// ============================================================================

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use gtk4::prelude::*;
use gtk4::{
    Application, ApplicationWindow, Box as GtkBox, Button, DropDown, Entry, FileDialog,
    FileFilter, Image, Label, ListBox, MenuButton, Orientation, Popover, ProgressBar,
    ScrolledWindow, SearchEntry, Spinner, Stack, StackTransitionType, TextView, Window,
};

/// Libellé court d'un trainer pour le menu déroulant : « %20 » décodé et nom
/// tronqué (les noms FLiNG dépassent la largeur de la fenêtre). Le chemin
/// complet reste mémorisé dans la liste `trainers` (index du combo) et le
/// tooltip du menu affiche les noms complets.
fn trainer_label(name: &str) -> String {
    let decoded = name.replace("%20", " ");
    if decoded.chars().count() > 30 {
        let mut s: String = decoded.chars().take(28).collect();
        s.push('…');
        s
    } else {
        decoded
    }
}

/// Ferme le popover d'options après un clic sur l'un de ses boutons.
fn close_popover_on_click(btn: &Button, pop: &Popover) {
    let p = pop.clone();
    btn.connect_clicked(move |_| p.popdown());
}

/// Copie `text` dans le presse-papier du système.
fn copy_to_clipboard(text: &str) -> bool {
    if let Some(display) = gtk4::gdk::Display::default() {
        let clip = display.clipboard();
        clip.set_text(text);
        true
    } else {
        false
    }
}

/// Fenêtre d'activité indéterminée (barre de progression qui défile en boucle +
/// spinner) affichée pendant les opérations longues (premier lancement WeMod,
/// installation de WeMod).
struct BusyWin {
    win: Window,
    done: Rc<RefCell<bool>>,
}

impl BusyWin {
    fn show(title: &str, message: &str) -> BusyWin {
        let win = Window::new();
        win.set_title(Some(title));
        win.set_default_size(500, -1);
        win.set_resizable(false);

        let content = GtkBox::new(Orientation::Vertical, 14);
        content.set_margin_start(20);
        content.set_margin_end(20);
        content.set_margin_top(18);
        content.set_margin_bottom(18);

        let lbl = Label::new(Some(message));
        lbl.set_wrap(true);
        lbl.set_xalign(0.0);

        let row = GtkBox::new(Orientation::Horizontal, 10);
        let spinner = Spinner::new();
        spinner.set_size_request(24, 24);
        spinner.start();
        let pb = ProgressBar::new();
        pb.set_show_text(false);
        pb.set_pulse_step(0.08);
        pb.set_hexpand(true);
        pb.set_valign(gtk4::Align::Center);
        row.append(&spinner);
        row.append(&pb);

        content.append(&lbl);
        content.append(&row);
        win.set_child(Some(&content));
        win.present();

        let done = Rc::new(RefCell::new(false));
        let done2 = done.clone();
        let pb2 = pb.clone();
        let sp2 = spinner.clone();
        gtk4::glib::timeout_add_local(std::time::Duration::from_millis(100), move || {
            if *done2.borrow() {
                sp2.stop();
                gtk4::glib::ControlFlow::Break
            } else {
                pb2.pulse();
                gtk4::glib::ControlFlow::Continue
            }
        });
        BusyWin { win, done }
    }

    fn close(&self) {
        *self.done.borrow_mut() = true;
        self.win.close();
    }
}

/// Dialogue d'ajout : sélection limitée aux fichiers .exe.
fn exe_filter() -> Option<FileFilter> {
    let f = FileFilter::new();
    f.set_name(Some("Fichiers .exe"));
    f.add_pattern("*.exe");
    Some(f)
}

/// Lignes actuellement affichées (permet de vider le ListBox sans ContainerExt).
type Rows = Rc<RefCell<Vec<GtkBox>>>;

/// Processus lancés par jeu : clé = chemin exe, valeur = (pid jeu, pid trainer/wemod, instant de lancement).
type Running = Rc<RefCell<HashMap<String, (u32, Option<u32>, std::time::Instant)>>>;

/// Ouvre un dossier local dans le gestionnaire de fichiers du bureau (`xdg-open`)
/// sans bloquer la boucle GTK et en récoltant le sous-processus.
fn open_folder_in_file_manager(dir: &std::path::Path, status: &Label) {
    let target = if dir.exists() {
        dir.to_path_buf()
    } else if let Some(parent) = dir.parent().filter(|p| p.exists()) {
        parent.to_path_buf()
    } else {
        status.set_label(&format!("Dossier introuvable : {}", dir.display()));
        return;
    };
    match std::process::Command::new("xdg-open")
        .arg(&target)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
    {
        Ok(mut child) => {
            status.set_label(&format!("Dossier ouvert : {}", target.display()));
            std::thread::spawn(move || {
                let _ = child.wait();
            });
        }
        Err(e) => status.set_label(&format!("Impossible d'ouvrir {} : {}", target.display(), e)),
    }
}

struct LibraryViewState {
    mode: Rc<Cell<crate::config::ViewMode>>,
    scale: Rc<Cell<crate::config::GridScale>>,
    sort: Rc<Cell<crate::config::SortOrder>>,
    filter: Rc<RefCell<String>>,
    stack: Stack,
    grid_scroll: ScrolledWindow,
    grid_box: GtkBox,
    grid_cards: Rc<RefCell<Vec<GtkBox>>>,
    grid_cols: Rc<Cell<usize>>,
    stats_lbl: Label,
    empty_title: Label,
    empty_sub: Label,
}

/// Calcule le nombre de colonnes pouvant tenir dans `avail_w` pixels sans rognage.
fn compute_grid_cols(avail_w: i32, scale: crate::config::GridScale) -> usize {
    let card_w = scale.poster_width();
    let gap = 14;
    // Avant la première allocation Wayland (avail_w <= 60), largeur utile d'une
    // fenêtre 980 px (~920 px) -> 5 colonnes nettes en taille M (168 px).
    let eff_w = if avail_w > 60 { (avail_w - 22).max(card_w) } else { 920 };
    ((eff_w + gap) / (card_w + gap)).clamp(1, 24) as usize
}

/// Construit un bouton de barre d'outils avec icône symbolique GTK4 nette + libellé.
fn make_icon_button(icon_name: &str, text: &str, tooltip: &str) -> (Button, Label) {
    let btn = Button::new();
    let row = GtkBox::new(Orientation::Horizontal, 6);
    row.set_halign(gtk4::Align::Center);
    let img = Image::from_icon_name(icon_name);
    img.set_pixel_size(15);
    let lbl = Label::new(Some(text));
    row.append(&img);
    row.append(&lbl);
    btn.set_child(Some(&row));
    btn.set_tooltip_text(Some(tooltip));
    (btn, lbl)
}

/// Répartit `cards` en lignes horizontales (`GtkBox` `Align::Start`) de `cols` cartes.
/// Contrairement à `GtkFlowBox`, garantit que 2 jeux s'affichent côte à côte sur la
/// même ligne sans jamais s'étirer, tout en passant à la ligne quand la fenêtre rétrécit.
fn repack_grid_rows(grid_box: &GtkBox, cards: &[GtkBox], cols: usize) {
    let cols = cols.max(1);
    for card in cards {
        if let Some(parent_row) = card.parent().and_then(|p| p.downcast::<GtkBox>().ok()) {
            parent_row.remove(card);
        }
    }
    while let Some(old_row) = grid_box.first_child() {
        grid_box.remove(&old_row);
    }
    for chunk in cards.chunks(cols) {
        let row = GtkBox::new(Orientation::Horizontal, 14);
        row.set_halign(gtk4::Align::Start);
        row.set_valign(gtk4::Align::Start);
        for card in chunk {
            row.append(card);
        }
        grid_box.append(&row);
    }
}

thread_local! {
    static VIEW_STATE: RefCell<Option<LibraryViewState>> = const { RefCell::new(None) };
}

// ------------------------------------------------------------------ entrée --
pub fn run(root: crate::config::AppRoot) -> anyhow::Result<()> {
    let app = Application::builder()
        .application_id("fr.julien68.CopyLauncher")
        .build();
    // Fenêtre principale mémorisée : un second « activate » (relance du
    // programme alors que l'instance tourne) remet la fenêtre existante au
    // premier plan au lieu de construire une seconde interface.
    let main_win: Rc<RefCell<Option<ApplicationWindow>>> = Rc::new(RefCell::new(None));
    app.connect_activate({
        let w = main_win.clone();
        let root = root.clone();
        move |app| {
            if let Some(win) = w.borrow().as_ref() {
                win.present();
                return;
            }
            let win = build_ui(app, root.clone());
            *w.borrow_mut() = Some(win);
        }
    });
    app.run();
    Ok(())
}

fn build_ui(app: &Application, root: crate::config::AppRoot) -> ApplicationWindow {
    crate::ui_wemod::install_app_css();

    let games = Rc::new(RefCell::new(
        crate::config::GameList::load(&root).unwrap_or_default()));
    let rows: Rows = Rc::new(RefCell::new(Vec::new()));
    let running: Running = Rc::new(RefCell::new(HashMap::new()));
    if std::env::var("COPY_LAUNCHER_TEST_RUNNING").ok().as_deref() == Some("1")
        && let Some(first) = games.borrow().games.first()
    {
        running.borrow_mut().insert(
            first.exe.to_string_lossy().into_owned(),
            (999_999, None, std::time::Instant::now()),
        );
    }

    // ---------- widgets -------------------------------------------------------
    let content = GtkBox::new(Orientation::Vertical, 10);
    content.set_margin_start(16);
    content.set_margin_end(16);
    content.set_margin_top(14);
    content.set_margin_bottom(14);

    let bar = GtkBox::new(Orientation::Horizontal, 7);
    bar.add_css_class("toolbar-box");
    let title = Label::new(Some("Ma bibliothèque"));
    title.set_hexpand(true);
    title.set_xalign(0.0);
    title.set_width_chars(6);
    title.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    title.add_css_class("app-title");

    let (add_btn, _) = make_icon_button(
        "list-add-symbolic",
        "Ajouter",
        "Ajouter manuellement un exécutable Windows (.exe)",
    );
    let (deps_btn, _) = make_icon_button(
        "emblem-system-symbolic",
        "Dépendances",
        "Vérifier les paquets système requis et gérer l'installation de WeMod",
    );
    let (data_btn, _) = make_icon_button(
        "folder-symbolic",
        "Données",
        &format!("Dossier de données : {}", root.0.display()),
    );
    let (update_btn, update_lbl) = make_icon_button(
        "view-refresh-symbolic",
        "Mise à jour",
        "Vérifier si une mise à jour de Copy Launcher est disponible",
    );
    let pending_update: Rc<RefCell<Option<crate::update::Update>>> = Rc::new(RefCell::new(None));

    let list = ListBox::default();
    list.set_selection_mode(gtk4::SelectionMode::None);
    list.add_css_class("games-list");
    let list_scroll = ScrolledWindow::default();
    list_scroll.set_policy(gtk4::PolicyType::Never, gtk4::PolicyType::Automatic);
    list_scroll.set_overlay_scrolling(false);
    list_scroll.set_kinetic_scrolling(true);
    list_scroll.set_vexpand(true);
    list_scroll.set_child(Some(&list));

    let grid_box = GtkBox::new(Orientation::Vertical, 14);
    grid_box.set_halign(gtk4::Align::Fill);
    grid_box.set_valign(gtk4::Align::Start);
    grid_box.set_margin_top(6);
    grid_box.set_margin_bottom(10);
    grid_box.set_margin_start(8);
    grid_box.set_margin_end(8);
    grid_box.add_css_class("games-grid");

    let grid_scroll = ScrolledWindow::default();
    // PolicyType::External en horizontal : aucune barre horizontale ET n'impose pas la
    // largeur d'une ligne complète comme largeur minimale de la fenêtre, ce qui permet de
    // réduire librement la fenêtre et de déclencher le passage à la ligne des cartes !
    grid_scroll.set_policy(gtk4::PolicyType::External, gtk4::PolicyType::Automatic);
    grid_scroll.set_overlay_scrolling(false);
    grid_scroll.set_kinetic_scrolling(true);
    grid_scroll.set_vexpand(true);
    grid_scroll.set_child(Some(&grid_box));

    // État vide élégant (bibliothèque vide ou filtre sans résultat)
    let empty_wrap = GtkBox::new(Orientation::Vertical, 12);
    empty_wrap.set_valign(gtk4::Align::Center);
    empty_wrap.set_halign(gtk4::Align::Center);
    empty_wrap.set_vexpand(true);
    empty_wrap.add_css_class("empty-hero");
    let empty_icon = Image::from_icon_name("applications-games-symbolic");
    empty_icon.set_pixel_size(48);
    empty_icon.add_css_class("dim-label");
    let empty_title = Label::new(Some("Aucun jeu dans votre bibliothèque"));
    empty_title.add_css_class("title-3");
    let empty_sub = Label::new(Some(
        "Cliquez sur « 🔍 Rechercher un jeu » pour scanner Steam, Heroic, Lutris ou Bottles, ou ajoutez un fichier .exe.",
    ));
    empty_sub.set_wrap(true);
    empty_sub.set_max_width_chars(56);
    empty_sub.set_justify(gtk4::Justification::Center);
    empty_sub.add_css_class("dim-label");
    empty_wrap.append(&empty_icon);
    empty_wrap.append(&empty_title);
    empty_wrap.append(&empty_sub);

    let stack = Stack::new();
    stack.set_vexpand(true);
    stack.set_transition_type(StackTransitionType::Crossfade);
    stack.set_transition_duration(180);
    stack.add_named(&grid_scroll, Some("grid"));
    stack.add_named(&list_scroll, Some("list"));
    stack.add_named(&empty_wrap, Some("empty"));

    let mut initial_mode = crate::config::load_view_mode();
    let mut initial_scale = crate::config::load_grid_scale();
    if let Ok(tv) = std::env::var("COPY_LAUNCHER_TEST_VIEW") {
        match tv.as_str() {
            "list" => initial_mode = crate::config::ViewMode::List,
            "grid_s" => {
                initial_mode = crate::config::ViewMode::Grid;
                initial_scale = crate::config::GridScale::Compact;
            }
            "grid_l" => {
                initial_mode = crate::config::ViewMode::Grid;
                initial_scale = crate::config::GridScale::Large;
            }
            "grid" => initial_mode = crate::config::ViewMode::Grid,
            _ => {}
        }
    }
    let initial_sort = crate::config::load_sort_order();
    let view_mode = Rc::new(Cell::new(initial_mode));
    let grid_scale = Rc::new(Cell::new(initial_scale));
    let sort_order = Rc::new(Cell::new(initial_sort));
    let filter_query = Rc::new(RefCell::new(String::new()));
    let stats_pill_box = GtkBox::new(Orientation::Horizontal, 6);
    stats_pill_box.add_css_class("stats-pill");
    stats_pill_box.set_valign(gtk4::Align::Center);
    let stats_icon = Image::from_icon_name("applications-games-symbolic");
    stats_icon.set_pixel_size(15);
    let stats_lbl = Label::new(Some("0 jeu"));
    stats_pill_box.append(&stats_icon);
    stats_pill_box.append(&stats_lbl);
    let grid_cols = Rc::new(Cell::new(0usize));

    // Recalcul dynamique du nombre de colonnes de la grille au redimensionnement de la fenêtre
    {
        let sc_resp = grid_scale.clone();
        let cols_cell = grid_cols.clone();
        grid_scroll.add_tick_callback(move |scroll, _| {
            let avail_w = scroll.width();
            if avail_w > 60 {
                let cols = compute_grid_cols(avail_w, sc_resp.get());
                if cols_cell.get() != cols {
                    cols_cell.set(cols);
                    VIEW_STATE.with(|slot| {
                        if let Some(vs) = slot.borrow().as_ref()
                            && vs.mode.get() == crate::config::ViewMode::Grid
                        {
                            let cards = vs.grid_cards.borrow();
                            if !cards.is_empty() {
                                repack_grid_rows(&vs.grid_box, &cards, cols);
                            }
                        }
                    });
                }
            }
            gtk4::glib::ControlFlow::Continue
        });
    }

    VIEW_STATE.with(|slot| {
        *slot.borrow_mut() = Some(LibraryViewState {
            mode: view_mode.clone(),
            scale: grid_scale.clone(),
            sort: sort_order.clone(),
            filter: filter_query.clone(),
            stack: stack.clone(),
            grid_scroll: grid_scroll.clone(),
            grid_box: grid_box.clone(),
            grid_cards: Rc::new(RefCell::new(Vec::new())),
            grid_cols: grid_cols.clone(),
            stats_lbl: stats_lbl.clone(),
            empty_title: empty_title.clone(),
            empty_sub: empty_sub.clone(),
        });
    });

    let status = Label::default();
    status.set_wrap(true);
    status.set_xalign(0.0);
    status.set_margin_top(2);
    status.add_css_class("status-bar");
    status.set_visible(false);
    status.connect_label_notify(|lbl| {
        lbl.set_visible(!lbl.label().trim().is_empty());
    });

    let (def_w, def_h) = std::env::var("COPY_LAUNCHER_TEST_SIZE")
        .ok()
        .and_then(|s| {
            let (w, h) = s.split_once('x')?;
            Some((w.parse::<i32>().ok()?, h.parse::<i32>().ok()?))
        })
        .unwrap_or((980, 576));

    // ---------- fenêtre principale (format compact & équilibré à l'ouverture) ----
    let win = ApplicationWindow::builder()
        .application(app)
        .title(&format!("Copy Launcher {}", crate::config::VERSION))
        .default_width(def_w)
        .default_height(def_h)
        .build();

    let refresh_all: Rc<dyn Fn()> = {
        let l = list.clone();
        let g = games.clone();
        let r = root.clone();
        let s = status.clone();
        let rw = rows.clone();
        let rn = running.clone();
        Rc::new(move || {
            refresh(&l, &g, &r, &s, &rw, &rn);
        })
    };

    let wemod_banner = crate::ui_wemod::build_wemod_banner(&win, &root, &status, refresh_all.clone());

    // ---------- barre de titre -------------------------------------------------
    let (search_btn, _) = make_icon_button(
        "system-search-symbolic",
        "Rechercher",
        "Scanner les jeux installés (Steam, Heroic, Lutris, Bottles, Faugus)",
    );

    bar.append(&title);
    bar.append(&add_btn);
    bar.append(&search_btn);
    bar.append(&deps_btn);
    bar.append(&data_btn);
    bar.append(&update_btn);

    // ---------- sous-barre bibliothèque : compteur + tri + filtre + taille + switch Grille/Liste ---
    let subbar = GtkBox::new(Orientation::Horizontal, 8);
    subbar.add_css_class("subbar-box");

    let spacer = GtkBox::new(Orientation::Horizontal, 0);
    spacer.set_hexpand(true);

    let sort_combo = DropDown::from_strings(&[
        "Tri : Ajout",
        "Tri : A → Z",
        "Tri : En cours",
        "Tri : Note ★",
    ]);
    sort_combo.set_selected(initial_sort.to_index());
    sort_combo.set_tooltip_text(Some("Trier l'affichage de votre bibliothèque"));
    sort_combo.connect_selected_notify({
        let so = sort_order.clone();
        let ref_cb = refresh_all.clone();
        move |dd| {
            let next = crate::config::SortOrder::from_index(dd.selected());
            if so.get() != next {
                so.set(next);
                crate::config::save_sort_order(next);
                (ref_cb)();
            }
        }
    });

    let filter_entry = SearchEntry::new();
    filter_entry.set_placeholder_text(Some("Filtrer (Ctrl+F)…"));
    filter_entry.set_tooltip_text(Some(
        "Filtrer instantanément par titre ou exécutable (Ctrl+F pour cibler, Échap pour effacer)",
    ));
    filter_entry.set_width_chars(10);
    filter_entry.set_max_width_chars(24);
    filter_entry.add_css_class("filter-entry");
    filter_entry.connect_search_changed({
        let fq = filter_query.clone();
        let ref_cb = refresh_all.clone();
        move |entry| {
            *fq.borrow_mut() = entry.text().trim().to_lowercase();
            (ref_cb)();
        }
    });
    filter_entry.connect_stop_search({
        let win_focus = win.clone();
        move |entry| {
            entry.set_text("");
            gtk4::prelude::GtkWindowExt::set_focus(&win_focus, Option::<&gtk4::Widget>::None);
        }
    });

    // Raccourci global Ctrl+F pour cibler instantanément le filtre de bibliothèque
    {
        let key_ctrl = gtk4::EventControllerKey::new();
        let fe = filter_entry.clone();
        key_ctrl.connect_key_pressed(move |_, key, _, mods| {
            if mods.contains(gtk4::gdk::ModifierType::CONTROL_MASK)
                && (key == gtk4::gdk::Key::f || key == gtk4::gdk::Key::F)
            {
                fe.grab_focus();
                fe.select_region(0, -1);
                gtk4::glib::Propagation::Stop
            } else {
                gtk4::glib::Propagation::Proceed
            }
        });
        win.add_controller(key_ctrl);
    }

    // Sélecteur de taille des jaquettes en mode Grille : [ S | M | L ]
    let scale_box = GtkBox::new(Orientation::Horizontal, 2);
    scale_box.add_css_class("view-switcher");
    scale_box.set_visible(initial_mode == crate::config::ViewMode::Grid);

    let btn_s = Button::with_label("S");
    let btn_m = Button::with_label("M");
    let btn_l = Button::with_label("L");
    btn_s.set_tooltip_text(Some("Petites jaquettes (144×216 — bibliothèque dense)"));
    btn_m.set_tooltip_text(Some("Jaquettes moyennes (176×264 — équilibré)"));
    btn_l.set_tooltip_text(Some("Grandes jaquettes (214×321 — mise en valeur)"));
    for b in [&btn_s, &btn_m, &btn_l] {
        b.add_css_class("scale-toggle-btn");
        scale_box.append(b);
    }

    let apply_scale_style = {
        let (bs, bm, bl) = (btn_s.clone(), btn_m.clone(), btn_l.clone());
        move |sc: crate::config::GridScale| {
            bs.remove_css_class("scale-toggle-active");
            bm.remove_css_class("scale-toggle-active");
            bl.remove_css_class("scale-toggle-active");
            match sc {
                crate::config::GridScale::Compact => bs.add_css_class("scale-toggle-active"),
                crate::config::GridScale::Normal => bm.add_css_class("scale-toggle-active"),
                crate::config::GridScale::Large => bl.add_css_class("scale-toggle-active"),
            }
        }
    };
    apply_scale_style(initial_scale);

    for (btn, target_sc) in [
        (&btn_s, crate::config::GridScale::Compact),
        (&btn_m, crate::config::GridScale::Normal),
        (&btn_l, crate::config::GridScale::Large),
    ] {
        btn.connect_clicked({
            let gs = grid_scale.clone();
            let apply = apply_scale_style.clone();
            let ref_cb = refresh_all.clone();
            move |_| {
                if gs.get() != target_sc {
                    gs.set(target_sc);
                    crate::config::save_grid_scale(target_sc);
                    apply(target_sc);
                    (ref_cb)();
                }
            }
        });
    }

    let switcher = GtkBox::new(Orientation::Horizontal, 3);
    switcher.add_css_class("view-switcher");

    let grid_toggle = Button::new();
    let gt_box = GtkBox::new(Orientation::Horizontal, 6);
    gt_box.append(&Image::from_icon_name("view-grid-symbolic"));
    gt_box.append(&Label::new(Some("Grille")));
    grid_toggle.set_child(Some(&gt_box));
    grid_toggle.add_css_class("view-toggle-btn");
    grid_toggle.set_tooltip_text(Some("Affichage en galerie de jaquettes (ratio 2:3 respecté)"));

    let list_toggle = Button::new();
    let lt_box = GtkBox::new(Orientation::Horizontal, 6);
    lt_box.append(&Image::from_icon_name("view-list-symbolic"));
    lt_box.append(&Label::new(Some("Liste")));
    list_toggle.set_child(Some(&lt_box));
    list_toggle.add_css_class("view-toggle-btn");
    list_toggle.set_tooltip_text(Some("Affichage en liste détaillée"));

    let apply_toggle_style = {
        let gt = grid_toggle.clone();
        let lt = list_toggle.clone();
        let sb = scale_box.clone();
        move |m: crate::config::ViewMode| {
            let is_grid = m == crate::config::ViewMode::Grid;
            sb.set_visible(is_grid);
            if is_grid {
                gt.add_css_class("view-toggle-active");
                lt.remove_css_class("view-toggle-active");
            } else {
                lt.add_css_class("view-toggle-active");
                gt.remove_css_class("view-toggle-active");
            }
        }
    };
    apply_toggle_style(initial_mode);

    grid_toggle.connect_clicked({
        let vm = view_mode.clone();
        let apply = apply_toggle_style.clone();
        let ref_cb = refresh_all.clone();
        move |_| {
            if vm.get() != crate::config::ViewMode::Grid {
                vm.set(crate::config::ViewMode::Grid);
                crate::config::save_view_mode(crate::config::ViewMode::Grid);
                apply(crate::config::ViewMode::Grid);
                (ref_cb)();
            }
        }
    });

    list_toggle.connect_clicked({
        let vm = view_mode.clone();
        let apply = apply_toggle_style;
        let ref_cb = refresh_all.clone();
        move |_| {
            if vm.get() != crate::config::ViewMode::List {
                vm.set(crate::config::ViewMode::List);
                crate::config::save_view_mode(crate::config::ViewMode::List);
                apply(crate::config::ViewMode::List);
                (ref_cb)();
            }
        }
    });

    switcher.append(&grid_toggle);
    switcher.append(&list_toggle);

    subbar.append(&stats_pill_box);
    subbar.append(&spacer);
    subbar.append(&filter_entry);
    subbar.append(&sort_combo);
    subbar.append(&scale_box);
    subbar.append(&switcher);

    content.append(&bar);
    content.append(&wemod_banner);
    content.append(&subbar);
    content.append(&stack);
    content.append(&status);

    // ---------- refresh (reconstruction des lignes) ---------------------------
    refresh(&list, &games, &root, &status, &rows, &running);

    // ---------- surveillance automatique de fin de jeu (masque ■ Arrêter) -----
    {
        let l_w = list.clone();
        let g_w = games.clone();
        let r_w = root.clone();
        let s_w = status.clone();
        let rw_w = rows.clone();
        let rn_w = running.clone();
        gtk4::glib::timeout_add_local(std::time::Duration::from_millis(2500), move || {
            let finished_keys: Vec<String> = {
                let rb = rn_w.borrow();
                rb.iter()
                    .filter_map(|(k, &(gpid, _tpid, started))| {
                        if started.elapsed() < std::time::Duration::from_secs(15) {
                            return None;
                        }
                        let wrapper_alive =
                            gpid > 0 && std::path::Path::new(&format!("/proc/{gpid}")).exists();
                        if wrapper_alive {
                            return None;
                        }
                        let exe = PathBuf::from(k);
                        let pfx = r_w.game_prefix(&exe);
                        if crate::prefix::game_process_running(&pfx, &exe) {
                            None
                        } else {
                            Some(k.clone())
                        }
                    })
                    .collect()
            };
            if !finished_keys.is_empty() {
                {
                    let mut rb = rn_w.borrow_mut();
                    for k in &finished_keys {
                        rb.remove(k);
                    }
                }
                refresh(&l_w, &g_w, &r_w, &s_w, &rw_w, &rn_w);
            }
            gtk4::glib::ControlFlow::Continue
        });
    }

    // ---------- bouton "Ajouter un jeu" -----------------------------------------
    add_btn.connect_clicked({
        let root_c = root.clone();
        let games_c = games.clone();
        let list_c = list.clone();
        let status_c = status.clone();
        let rows_c = rows.clone();
        let running_c = running.clone();
        move |_| {
            let rc = root_c.clone();
            let gc = games_c.clone();
            let lc = list_c.clone();
            let sc = status_c.clone();
            let rw = rows_c.clone();
            let rn = running_c.clone();
            let fdlg = FileDialog::new();
            fdlg.set_title("Sélectionner le fichier du jeu (.exe)");
            // sélection limitée aux fichiers .exe dans le dialogue
            fdlg.set_default_filter(exe_filter().as_ref());
            fdlg.open(
                Option::<&ApplicationWindow>::None,
                Option::<&gtk4::gio::Cancellable>::None,
                move |res| {
                    match res {
                        Ok(file) => {
                            let exe = file.path().unwrap_or_default();
                            add_game_flow(&rc, &gc, &lc, &sc, &rw, &rn, exe);
                        }
                        Err(e) => sc.set_label(&format!("Sélection annulée : {}", e)),
                    }
                });
        }
    });

    // ---------- bouton "Dépendances" ---------------------------------------------
    deps_btn.connect_clicked({
        let w_deps = win.clone();
        let root_deps = root.clone();
        let status_deps = status.clone();
        let refresh_deps = refresh_all.clone();
        move |_| {
            open_deps_window(&w_deps, &root_deps, &status_deps, refresh_deps.clone());
        }
    });

    // ---------- bouton "📁 Données" : choisir / déplacer le dossier de données ----
    data_btn.connect_clicked({
        let w = win.clone();
        let root_c = root.clone();
        let status_c = status.clone();
        move |_| {
            open_data_window(&w, &root_c, &status_c);
        }
    });

    // ---------- nouvelle version sur GitHub : bouton + popup interactive ----
    update_btn.connect_clicked({
        let w = win.clone();
        let st = status.clone();
        let pu = pending_update.clone();
        move |_| {
            if let Some(u) = pu.borrow().as_ref() {
                crate::ui_update::show_update_popup(&w, u);
            } else {
                crate::ui_update::check_and_prompt_manual(&w, &st);
            }
        }
    });

    {
        let (tx, rx) = std::sync::mpsc::channel::<Option<crate::update::Update>>();
        std::thread::spawn(move || {
            let r = crate::update::check(crate::config::VERSION).ok().flatten();
            let _ = tx.send(r);
        });
        let rx = Rc::new(RefCell::new(rx));
        let ub = update_btn.clone();
        let ul = update_lbl.clone();
        let pu = pending_update.clone();
        let st = status.clone();
        let w = win.clone();
        gtk4::glib::timeout_add_local(std::time::Duration::from_millis(250), move || {
            use std::sync::mpsc::TryRecvError;
            match rx.borrow_mut().try_recv() {
                Ok(Some(u)) => {
                    ul.set_label(&format!("⬆ Mise à jour {}", u.latest));
                    ub.add_css_class("suggested-action");
                    ub.set_tooltip_text(Some(&format!(
                        "Version {} disponible (actuelle : {}) — cliquer pour installer",
                        u.latest, u.current
                    )));
                    st.set_label(&format!(
                        "Nouvelle version {} disponible (actuelle : {}).",
                        u.latest, u.current
                    ));
                    *pu.borrow_mut() = Some(u.clone());
                    crate::ui_update::show_update_popup(&w, &u);
                    gtk4::glib::ControlFlow::Break
                }
                Ok(None) | Err(TryRecvError::Disconnected) => gtk4::glib::ControlFlow::Break,
                Err(TryRecvError::Empty) => gtk4::glib::ControlFlow::Continue,
            }
        });
    }

    // ---------- bouton "Rechercher un jeu" (Steam / Heroic / Faugus) ----------
    search_btn.connect_clicked({
        let w = win.clone();
        let root_c = root.clone();
        let games_c = games.clone();
        let list_c = list.clone();
        let status_c = status.clone();
        let rows_c = rows.clone();
        let running_c = running.clone();
        move |_| {
            open_search_window(&w, &root_c, &games_c, &list_c, &status_c, &rows_c, &running_c);
        }
    });

    win.set_child(Some(&content));
    win.present();
    maybe_capture_test_screenshot(&win);
    win
}

/// Si `COPY_LAUNCHER_SCREENSHOT=/chemin/image.png` est défini, attend que la
/// mise en page et le rendu GPU Wayland/GTK4 soient stabilisés, capture un PNG
/// exact de la fenêtre via `WidgetPaintable` + `gsk::Renderer`, puis ferme l'app.
fn maybe_capture_test_screenshot(win: &ApplicationWindow) {
    let Ok(out_path) = std::env::var("COPY_LAUNCHER_SCREENSHOT") else {
        return;
    };
    if out_path.trim().is_empty() {
        return;
    }
    let w = win.clone();
    gtk4::glib::timeout_add_local(std::time::Duration::from_millis(550), move || {
        let width = w.width().max(1) as f32;
        let height = w.height().max(1) as f32;
        let paintable = gtk4::WidgetPaintable::new(Some(&w));
        let snapshot = gtk4::Snapshot::new();
        paintable.snapshot(&snapshot, width as f64, height as f64);
        if let Some(node) = snapshot.to_node()
            && let Some(renderer) = w.renderer()
        {
            let rect = gtk4::graphene::Rect::new(0.0, 0.0, width, height);
            let tex = renderer.render_texture(&node, Some(&rect));
            let _ = tex.save_to_png(&out_path);
        }
        w.close();
        gtk4::glib::ControlFlow::Break
    });
}

// ============================================================================
// Fenêtre « Dossier de données » : choisir un autre emplacement (games.json,
// prefixes/, trainers/, wemod/, bin/, LISEZMO.txt…) et déplacer les données.
// ============================================================================
fn open_data_window(
    parent: &ApplicationWindow,
    root: &crate::config::AppRoot,
    status: &Label,
) {
    let win = Window::new();
    win.set_title(Some("Dossier de données"));
    win.set_transient_for(Some(parent));
    win.set_modal(true);
    win.set_default_size(700, -1);

    let content = GtkBox::new(Orientation::Vertical, 10);
    content.set_margin_start(18);
    content.set_margin_end(18);
    content.set_margin_top(16);
    content.set_margin_bottom(16);

    let head = Label::new(Some(&format!(
        "Dossier de données actuel :\n{}",
        root.0.display()
    )));
    head.set_wrap(true);
    head.set_xalign(0.0);
    head.set_selectable(true);
    content.append(&head);

    // contenu actuel du dossier (ce qui sera déplacé)
    let mut names: Vec<String> = std::fs::read_dir(&root.0)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    let info = Label::new(Some(&format!(
        "Contenu actuel : {}",
        if names.is_empty() { "(vide)".to_string() } else { names.join(", ") }
    )));
    info.set_wrap(true);
    info.set_xalign(0.0);
    content.append(&info);

    // nouveau dossier
    let row = GtkBox::new(Orientation::Horizontal, 8);
    let chosen = Label::new(Some("(aucun dossier choisi)"));
    chosen.set_hexpand(true);
    chosen.set_xalign(0.0);
    chosen.set_ellipsize(gtk4::pango::EllipsizeMode::Middle);
    chosen.set_selectable(true);
    let pick_btn = Button::with_label("Choisir un dossier…");
    row.append(&chosen);
    row.append(&pick_btn);
    content.append(&row);

    let chosen_path: Rc<RefCell<Option<PathBuf>>> = Rc::new(RefCell::new(None));
    pick_btn.connect_clicked({
        let chosen = chosen.clone();
        let cp = chosen_path.clone();
        move |_| {
            let cp2 = cp.clone();
            let chosen2 = chosen.clone();
            let fdlg = FileDialog::new();
            fdlg.set_title("Choisir le nouveau dossier de données");
            fdlg.select_folder(
                Option::<&gtk4::Window>::None,
                Option::<&gtk4::gio::Cancellable>::None,
                move |res| {
                    if let Ok(file) = res {
                        if let Some(p) = file.path() {
                            chosen2.set_label(&p.display().to_string());
                            chosen2.set_tooltip_text(Some(&p.display().to_string()));
                            *cp2.borrow_mut() = Some(p);
                        }
                    }
                },
            );
        }
    });

    let move_chk = gtk4::CheckButton::new();
    move_chk.set_label(Some("Déplacer les données existantes vers ce dossier"));
    move_chk.set_active(true);
    move_chk.set_tooltip_text(Some(
        "Coché : le contenu actuel (games.json, prefixes/, trainers/, wemod/, bin/, LISEZMO.txt…) \
est déplacé vers le nouveau dossier. Décoché : le nouveau dossier est utilisé tel quel.",
    ));
    content.append(&move_chk);

    let exe_inside = std::env::current_exe()
        .ok()
        .and_then(|e| e.canonicalize().ok())
        .map(|e| e.starts_with(root.0.canonicalize().unwrap_or_else(|_| root.0.clone())))
        .unwrap_or(false);
    let warn = Label::new(Some(if exe_inside {
        "⚠ Le programme (bin/) se trouve dans ce dossier : il sera déplacé aussi. \
Les raccourcis existants pointeront encore vers l'ancien emplacement — mets-les à jour. \
Redémarre Copy Launcher pour utiliser le nouveau dossier."
    } else {
        "Redémarre Copy Launcher pour utiliser le nouveau dossier."
    }));
    warn.set_wrap(true);
    warn.set_xalign(0.0);
    content.append(&warn);

    let result = Label::default();
    result.set_wrap(true);
    result.set_xalign(0.0);
    content.append(&result);

    let btns = GtkBox::new(Orientation::Horizontal, 8);
    let reset_btn = Button::with_label("Réinitialiser (détection auto)");
    reset_btn.set_tooltip_text(Some(
        "Oublie le dossier choisi : au prochain lancement, ~/.copy_launcher \
(ou la détection auto) est utilisé.",
    ));
    let apply_btn = Button::with_label("Appliquer");
    apply_btn.add_css_class("suggested-action");
    let close_btn = Button::with_label("Fermer");
    let spacer = Label::default();
    spacer.set_hexpand(true);
    btns.append(&reset_btn);
    btns.append(&spacer);
    btns.append(&apply_btn);
    btns.append(&close_btn);
    content.append(&btns);

    // ---------- réinitialisation complète : purge des données + relance ------
    let purge_sep = gtk4::Separator::new(Orientation::Horizontal);
    content.append(&purge_sep);
    let purge_btn = Button::with_label("🧹 Purger toutes les données et relancer Copy Launcher…");
    purge_btn.add_css_class("destructive-action");
    purge_btn.set_halign(gtk4::Align::Start);
    purge_btn.set_tooltip_text(Some(
        "Supprime la liste des jeux, les préfixes Proton/Wine, les trainers, WeMod et les logs, \
puis relance Copy Launcher (deux confirmations demandées)",
    ));
    purge_btn.connect_clicked({
        let parent_c = parent.clone();
        let win_c = win.clone();
        let root_c = root.clone();
        let status_c = status.clone();
        move |_| {
            open_purge_confirm1(&parent_c, &win_c, &root_c, &status_c);
        }
    });
    content.append(&purge_btn);

    close_btn.connect_clicked({
        let w = win.clone();
        move |_| {
            w.close();
        }
    });

    reset_btn.connect_clicked({
        let status_c = status.clone();
        let result_c = result.clone();
        move |_| match crate::config::clear_preference() {
            Ok(()) => {
                let msg = "Choix réinitialisé — au prochain lancement, dossier par défaut \
(~/.copy_launcher) ou détection auto.";
                result_c.set_label(msg);
                status_c.set_label(msg);
            }
            Err(e) => result_c.set_label(&format!("Échec : {e:#}")),
        }
    });

    apply_btn.connect_clicked({
        let cp = chosen_path.clone();
        let root_c = root.clone();
        let status_c = status.clone();
        let result_c = result.clone();
        let move_chk = move_chk.clone();
        let apply_btn = apply_btn.clone();
        let win_c = win.clone();
        move |_| {
            let Some(new_path) = cp.borrow().clone() else {
                result_c.set_label("Choisis d'abord un dossier avec « Choisir un dossier… ».");
                return;
            };
            let move_data = move_chk.is_active();
            apply_btn.set_sensitive(false);
            result_c.set_label("Déplacement en cours…");
            let (tx, rx) = std::sync::mpsc::channel::<Result<Vec<String>, String>>();
            let old = root_c.clone();
            let dest = new_path.clone();
            std::thread::spawn(move || {
                let r = old.relocate(&dest, move_data).map_err(|e| format!("{e:#}"));
                let _ = tx.send(r);
            });
            let rx = Rc::new(RefCell::new(rx));
            let st2 = status_c.clone();
            let res2 = result_c.clone();
            let ab = apply_btn.clone();
            let w2 = win_c.clone();
            let target = new_path.clone();
            gtk4::glib::timeout_add_local(std::time::Duration::from_millis(200), move || {
                use std::sync::mpsc::TryRecvError;
                match rx.borrow_mut().try_recv() {
                    Ok(Ok(moved)) => {
                        let msg = if moved.is_empty() {
                            format!(
                                "Dossier de données enregistré : {} — redémarre Copy Launcher.",
                                target.display()
                            )
                        } else {
                            format!(
                                "Données déplacées vers {} ({}) — redémarre Copy Launcher.",
                                target.display(),
                                moved.join(", ")
                            )
                        };
                        res2.set_label(&msg);
                        st2.set_label(&msg);
                        w2.close();
                        gtk4::glib::ControlFlow::Break
                    }
                    Ok(Err(e)) => {
                        res2.set_label(&format!("Échec : {e}"));
                        ab.set_sensitive(true);
                        gtk4::glib::ControlFlow::Break
                    }
                    Err(TryRecvError::Empty) => gtk4::glib::ControlFlow::Continue,
                    Err(_) => gtk4::glib::ControlFlow::Break,
                }
            });
        }
    });

    win.set_child(Some(&content));
    win.present();
}

// ============================================================================
// Purge complète des données (bouton de la fenêtre « Dossier de données ») :
// deux fenêtres de confirmation successives, puis suppression des données
// (games.json, prefixes/, trainers/, wemod/, logs/) et relance du lanceur.
// ============================================================================
fn purge_data_entries() -> &'static str {
    "• la liste des jeux (games.json)\n\
     • les préfixes Proton/Wine de chaque jeu (prefixes/)\n\
     • les trainers FLiNG (trainers/)\n\
     • WeMod installé et ses fichiers (wemod/)\n\
     • les journaux de lancement (logs/)"
}

/// Première confirmation : liste ce qui va être supprimé.
fn open_purge_confirm1(
    parent: &ApplicationWindow,
    data_win: &Window,
    root: &crate::config::AppRoot,
    status: &Label,
) {
    let dlg = Window::new();
    dlg.set_title(Some("Réinitialiser Copy Launcher"));
    dlg.set_transient_for(Some(data_win));
    dlg.set_modal(true);
    dlg.set_default_size(560, -1);
    dlg.set_resizable(false);

    let content = GtkBox::new(Orientation::Vertical, 12);
    content.set_margin_start(18);
    content.set_margin_end(18);
    content.set_margin_top(16);
    content.set_margin_bottom(16);

    let head = Label::new(Some("⚠ Réinitialiser Copy Launcher ?"));
    head.set_xalign(0.0);
    head.add_css_class("title-3");
    content.append(&head);

    let msg = Label::new(Some(&format!(
        "Cette opération va supprimer TOUTES les données de Copy Launcher dans :\n{}\n\n{}\n\n\
Les jeux installés (Steam, Heroic, Faugus…) ne sont pas touchés, et le programme \
(bin/) ainsi que LISEZMO.txt du dossier sont conservés.\n\n\
Copy Launcher sera relancé automatiquement à la fin.\n\nContinuer ?",
        root.0.display(),
        purge_data_entries()
    )));
    msg.set_wrap(true);
    msg.set_xalign(0.0);
    content.append(&msg);

    let hbar = GtkBox::new(Orientation::Horizontal, 8);
    let cancel_btn = Button::with_label("Annuler");
    let spacer = Label::default();
    spacer.set_hexpand(true);
    let next_btn = Button::with_label("Continuer…");
    next_btn.add_css_class("destructive-action");
    hbar.append(&cancel_btn);
    hbar.append(&spacer);
    hbar.append(&next_btn);
    content.append(&hbar);

    cancel_btn.connect_clicked({
        let d = dlg.clone();
        move |_| {
            d.close();
        }
    });
    next_btn.connect_clicked({
        let d = dlg.clone();
        let p = parent.clone();
        let dw = data_win.clone();
        let r = root.clone();
        let st = status.clone();
        move |_| {
            d.close();
            open_purge_confirm2(&p, &dw, &r, &st);
        }
    });

    dlg.set_child(Some(&content));
    dlg.present();
}

/// Deuxième confirmation : suppression définitive et relance.
fn open_purge_confirm2(
    parent: &ApplicationWindow,
    data_win: &Window,
    root: &crate::config::AppRoot,
    status: &Label,
) {
    let dlg = Window::new();
    dlg.set_title(Some("Dernière confirmation"));
    dlg.set_transient_for(Some(data_win));
    dlg.set_modal(true);
    dlg.set_default_size(560, -1);
    dlg.set_resizable(false);

    let content = GtkBox::new(Orientation::Vertical, 12);
    content.set_margin_start(18);
    content.set_margin_end(18);
    content.set_margin_top(16);
    content.set_margin_bottom(16);

    let head = Label::new(Some("Dernière confirmation"));
    head.set_xalign(0.0);
    head.add_css_class("title-3");
    content.append(&head);

    let msg = Label::new(Some(&format!(
        "Toutes ces données vont être supprimées DÉFINITIVEMENT de :\n{}\n\n{}\n\n\
Cette action est irréversible. Les processus en cours dans les préfixes des jeux \
seront arrêtés avant la suppression.\n\n\
Supprimer définitivement et relancer Copy Launcher ?",
        root.0.display(),
        purge_data_entries()
    )));
    msg.set_wrap(true);
    msg.set_xalign(0.0);
    content.append(&msg);

    let result = Label::default();
    result.set_wrap(true);
    result.set_xalign(0.0);
    content.append(&result);

    let hbar = GtkBox::new(Orientation::Horizontal, 8);
    let cancel_btn = Button::with_label("Annuler");
    let spacer = Label::default();
    spacer.set_hexpand(true);
    let purge_btn = Button::with_label("Oui, supprimer et relancer");
    purge_btn.add_css_class("destructive-action");
    hbar.append(&cancel_btn);
    hbar.append(&spacer);
    hbar.append(&purge_btn);
    content.append(&hbar);

    cancel_btn.connect_clicked({
        let d = dlg.clone();
        move |_| {
            d.close();
        }
    });

    purge_btn.connect_clicked({
        let root_c = root.clone();
        let st = status.clone();
        let res = result.clone();
        let ab = purge_btn.clone();
        let cb = cancel_btn.clone();
        let d = dlg.clone();
        let dw = data_win.clone();
        let p = parent.clone();
        move |_| {
            ab.set_sensitive(false);
            cb.set_sensitive(false);
            res.set_label("Suppression des données en cours…");
            let (tx, rx) = std::sync::mpsc::channel::<Result<Vec<String>, String>>();
            let r = root_c.clone();
            std::thread::spawn(move || {
                // arrête les processus en cours dans les préfixes avant de les supprimer
                if let Ok(gl) = crate::config::GameList::load(&r) {
                    for g in &gl.games {
                        let pfx = r.game_prefix(&g.exe);
                        if pfx.exists() {
                            crate::prefix::stop_prefix(
                                &pfx,
                                g.proton.as_deref().map(std::path::Path::new),
                            );
                        }
                    }
                }
                let out = r.purge_data().map_err(|e| format!("{e:#}"));
                let _ = tx.send(out);
            });
            let rx = Rc::new(RefCell::new(rx));
            let res2 = result.clone();
            let ab2 = ab.clone();
            let st2b = st.clone();
            let dw2 = dw.clone();
            let d2 = d.clone();
            let app_opt = p.application();
            gtk4::glib::timeout_add_local(std::time::Duration::from_millis(200), move || {
                use std::sync::mpsc::TryRecvError;
                match rx.borrow_mut().try_recv() {
                    Ok(Ok(removed)) => {
                        let msg = if removed.is_empty() {
                            "Aucune donnée à supprimer — relance de Copy Launcher…".to_string()
                        } else {
                            format!(
                                "Données supprimées ({}) — relance de Copy Launcher…",
                                removed.join(", ")
                            )
                        };
                        res2.set_label(&msg);
                        st2b.set_label(&msg);
                        match spawn_relaunch() {
                            Ok(()) => {
                                d2.close();
                                dw2.close();
                                match app_opt.clone() {
                                    Some(app) => {
                                        gtk4::glib::timeout_add_local(
                                            std::time::Duration::from_millis(300),
                                            move || {
                                                app.quit();
                                                gtk4::glib::ControlFlow::Break
                                            },
                                        );
                                    }
                                    None => std::process::exit(0),
                                }
                            }
                            Err(e) => {
                                res2.set_label(&format!("{msg}\n{e}"));
                                ab2.set_sensitive(true);
                            }
                        }
                        gtk4::glib::ControlFlow::Break
                    }
                    Ok(Err(e)) => {
                        res2.set_label(&format!("Échec : {e}"));
                        ab2.set_sensitive(true);
                        gtk4::glib::ControlFlow::Break
                    }
                    Err(TryRecvError::Empty) => gtk4::glib::ControlFlow::Continue,
                    Err(_) => gtk4::glib::ControlFlow::Break,
                }
            });
        }
    });

    dlg.set_child(Some(&content));
    dlg.present();
}

/// Relance le lanceur après la purge (délègue à `update::spawn_relaunch`, qui
/// gère proprement `/proc/self/exe` même si le binaire a été remplacé).
fn spawn_relaunch() -> Result<(), String> {
    crate::update::spawn_relaunch()
}

/// Fenêtre « Dépendances » : affiche l'état des dépendances runtime/build,
/// propose l'installation asynchrone (pkexec/sudo) des paquets système manquants,
/// et centralise l'état d'installation + désinstallation de WeMod.
fn open_deps_window(
    parent: &ApplicationWindow,
    root: &crate::config::AppRoot,
    status: &Label,
    on_changed: Rc<dyn Fn()>,
) {
    let report = crate::deps::check_all();
    let missing = report
        .distro
        .as_ref()
        .map(crate::deps::missing_packages)
        .unwrap_or_default();

    if report.missing_runtime.is_empty() && report.missing_build.is_empty() && missing.is_empty() {
        status.set_label("Dépendances système : tout est déjà installé ✓");
    }

    let win = Window::new();
    win.set_title(Some("Dépendances & WeMod"));
    win.set_transient_for(Some(parent));
    win.set_modal(true);
    win.set_default_size(620, -1);

    let content = GtkBox::new(Orientation::Vertical, 14);
    content.set_margin_start(20);
    content.set_margin_end(20);
    content.set_margin_top(18);
    content.set_margin_bottom(18);

    // --- Section 1 : WeMod (emplacement exact + installer / désinstaller) ---
    let wemod_hdr = Label::new(Some("WeMod (trainers interactifs)"));
    wemod_hdr.set_xalign(0.0);
    wemod_hdr.add_css_class("title-4");
    content.append(&wemod_hdr);

    let wemod_card = crate::ui_wemod::build_deps_wemod_section(&win, root, status, on_changed);
    content.append(&wemod_card);

    // --- Section 2 : Paquets système Linux ---
    let sys_hdr = Label::new(Some("Paquets et outils système"));
    sys_hdr.set_xalign(0.0);
    sys_hdr.add_css_class("title-4");
    content.append(&sys_hdr);

    let sys_card = GtkBox::new(Orientation::Vertical, 10);
    sys_card.add_css_class("deps-card");

    let summary = Label::new(Some(&report.render()));
    summary.set_xalign(0.0);
    summary.set_wrap(true);
    summary.set_selectable(true);
    summary.add_css_class("monospace");
    sys_card.append(&summary);

    let pkgs_txt = if missing.is_empty() {
        "✓ Tous les paquets système requis sont installés".to_string()
    } else {
        format!("Paquets à installer : {}", missing.join(" "))
    };
    let pkgs_lbl = Label::new(Some(&pkgs_txt));
    pkgs_lbl.set_xalign(0.0);
    pkgs_lbl.set_wrap(true);
    pkgs_lbl.set_selectable(true);
    if missing.is_empty() {
        pkgs_lbl.add_css_class("wemod-ok-title");
    }
    sys_card.append(&pkgs_lbl);
    content.append(&sys_card);

    let result = Label::default();
    result.set_xalign(0.0);
    result.set_wrap(true);
    content.append(&result);

    let hbar = GtkBox::new(Orientation::Horizontal, 8);
    hbar.set_halign(gtk4::Align::End);
    let close_btn = Button::with_label("Fermer");
    close_btn.connect_clicked({
        let w = win.clone();
        move |_| w.close()
    });

    if !missing.is_empty() {
        if let Some(distro) = report.distro.clone() {
            let install_btn = Button::with_label("⬇ Installer les dépendances");
            install_btn.add_css_class("suggested-action");
            let ib = install_btn.clone();
            let res2 = result.clone();
            let st2 = status.clone();
            let w2 = win.clone();
            install_btn.connect_clicked(move |_| {
                ib.set_sensitive(false);
                res2.set_label("Installation en cours (authentification administrateur)…");
                let busy = BusyWin::show(
                    "Installation des dépendances",
                    &format!("Installation de : {}…", missing.join(" ")),
                );
                let (tx, rx) = std::sync::mpsc::channel::<Result<(), String>>();
                let d_thread = distro.clone();
                let m_thread = missing.clone();
                std::thread::spawn(move || {
                    let r = crate::deps::install_packages(&d_thread, &m_thread)
                        .map_err(|e| format!("{e:#}"));
                    let _ = tx.send(r);
                });
                let rx = Rc::new(RefCell::new(rx));
                let ib2 = ib.clone();
                let res3 = res2.clone();
                let st3 = st2.clone();
                let w3 = w2.clone();
                gtk4::glib::timeout_add_local(std::time::Duration::from_millis(250), move || {
                    use std::sync::mpsc::TryRecvError;
                    match rx.borrow_mut().try_recv() {
                        Ok(Ok(())) => {
                            busy.close();
                            let msg = "Dépendances installées avec succès ✓";
                            res3.set_label(msg);
                            st3.set_label(msg);
                            w3.close();
                            gtk4::glib::ControlFlow::Break
                        }
                        Ok(Err(e)) => {
                            busy.close();
                            let msg = format!("Installation des dépendances : échec — {e}");
                            res3.set_label(&msg);
                            st3.set_label(&msg);
                            ib2.set_sensitive(true);
                            gtk4::glib::ControlFlow::Break
                        }
                        Err(TryRecvError::Empty) => gtk4::glib::ControlFlow::Continue,
                        Err(_) => {
                            busy.close();
                            ib2.set_sensitive(true);
                            gtk4::glib::ControlFlow::Break
                        }
                    }
                });
            });
            hbar.append(&install_btn);
        }
    }
    hbar.append(&close_btn);
    content.append(&hbar);

    win.set_child(Some(&content));
    win.present();
}

/// Ajoute un jeu : persistance immédiate + téléchargement asynchrone du trainer FLiNG.
fn add_game_flow(
    root: &crate::config::AppRoot,
    games: &Rc<RefCell<crate::config::GameList>>,
    list: &ListBox,
    status: &Label,
    rows: &Rows,
    running: &Running,
    exe: PathBuf,
) {
    let ext = exe.extension().map(|e| e.to_string_lossy().to_lowercase());
    if ext.as_deref() != Some("exe") {
        status.set_label(&format!(
            "« {} » n'a pas l'extension .exe — choix ignoré.",
            exe.display()
        ));
        return;
    }
    if let Err(e) = games.borrow_mut().upsert(&exe, root) {
        status.set_label(&format!("Erreur d'enregistrement : {}", e));
        return;
    }
    let name = exe.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let key = root.resolve_game_key(&exe);
    status.set_label(&format!(
        "Jeu ajouté — téléchargement du trainer FLiNG pour « {} » en arrière-plan…",
        name
    ));
    refresh(list, games, root, status, rows, running);

    if let Some(added) = games.borrow().games.iter().find(|g| g.exe == exe).cloned() {
        let (l_c, g_c, r_c, st_c, rw_c, rn_c) = (
            list.clone(),
            games.clone(),
            root.clone(),
            status.clone(),
            rows.clone(),
            running.clone(),
        );
        crate::ui_metadata::ensure_game_metadata_async(root.clone(), added, move |res| {
            if res.is_ok() {
                refresh(&l_c, &g_c, &r_c, &st_c, &rw_c, &rn_c);
            }
        });
    }

    spawn_trainer_download(
        root.clone(),
        key,
        name,
        list.clone(),
        games.clone(),
        status.clone(),
        rows.clone(),
        running.clone(),
        None,
    );
}

/// Télécharge un trainer FLiNG dans un thread dédié sans bloquer la boucle GTK,
/// puis rafraîchit la liste des jeux à la fin.
#[allow(clippy::too_many_arguments)]
fn spawn_trainer_download(
    root: crate::config::AppRoot,
    dir_key: String,
    title: String,
    list: ListBox,
    games: Rc<RefCell<crate::config::GameList>>,
    status: Label,
    rows: Rows,
    running: Running,
    btn_to_reenable: Option<Button>,
) {
    let (tx, rx) = std::sync::mpsc::channel::<Result<PathBuf, String>>();
    let r_thread = root.clone();
    std::thread::spawn(move || {
        let res = crate::trainer::fetch_trainer_named(&r_thread, &dir_key, &title)
            .map_err(|e| format!("{e:#}"));
        let _ = tx.send(res);
    });
    let rx = Rc::new(RefCell::new(rx));
    gtk4::glib::timeout_add_local(std::time::Duration::from_millis(250), move || {
        use std::sync::mpsc::TryRecvError;
        match rx.borrow_mut().try_recv() {
            Ok(Ok(p)) => {
                if let Some(b) = &btn_to_reenable {
                    b.set_sensitive(true);
                }
                status.set_label(&format!("Trainer installé : {}", p.display()));
                refresh(&list, &games, &root, &status, &rows, &running);
                gtk4::glib::ControlFlow::Break
            }
            Ok(Err(e)) => {
                if let Some(b) = &btn_to_reenable {
                    b.set_sensitive(true);
                }
                status.set_label(&format!(
                    "Trainer FLiNG non récupéré ({}) — bouton « 🔎 Trainer » pour chercher le bon.",
                    e
                ));
                gtk4::glib::ControlFlow::Break
            }
            Err(TryRecvError::Empty) => gtk4::glib::ControlFlow::Continue,
            Err(_) => {
                if let Some(b) = &btn_to_reenable {
                    b.set_sensitive(true);
                }
                gtk4::glib::ControlFlow::Break
            }
        }
    });
}

/// Reconstruit la vue active (Grille de jaquettes ou Liste détaillée), applique
/// le filtre instantané et synchronise la bannière WeMod ainsi que le compteur.
fn refresh(
    list: &ListBox,
    games: &Rc<RefCell<crate::config::GameList>>,
    root: &crate::config::AppRoot,
    status: &Label,
    rows: &Rows,
    running: &Running,
) {
    crate::ui_wemod::sync_banner_from_list(list, root);

    // 1. Nettoyage ListBox
    {
        let rb = rows.borrow();
        for w in rb.iter() {
            match w.parent() {
                Some(parent) => list.remove(&parent),
                None => list.remove(w),
            }
        }
    }
    rows.borrow_mut().clear();

    // 2. Lecture de l'état de vue (mode Grille/Liste, taille, tri, filtre)
    let (mode, scale, sort_ord, query) = VIEW_STATE.with(|slot| {
        if let Some(vs) = slot.borrow().as_ref() {
            for card in vs.grid_cards.borrow().iter() {
                if let Some(parent_row) = card.parent().and_then(|p| p.downcast::<GtkBox>().ok()) {
                    parent_row.remove(card);
                }
            }
            while let Some(old_row) = vs.grid_box.first_child() {
                vs.grid_box.remove(&old_row);
            }
            vs.grid_cards.borrow_mut().clear();
            (
                vs.mode.get(),
                vs.scale.get(),
                vs.sort.get(),
                vs.filter.borrow().clone(),
            )
        } else {
            (
                crate::config::ViewMode::List,
                crate::config::GridScale::Normal,
                crate::config::SortOrder::Added,
                String::new(),
            )
        }
    });

    let g = games.borrow();
    let total_games = g.games.len();
    let mut filtered: Vec<crate::config::Game> = g
        .games
        .iter()
        .filter(|gm| {
            if query.is_empty() {
                true
            } else {
                gm.name.to_lowercase().contains(&query)
                    || gm.exe.to_string_lossy().to_lowercase().contains(&query)
            }
        })
        .cloned()
        .collect();
    drop(g);

    // Détecte aussi d'éventuels processus déjà lancés pour mettre à jour le compteur
    for gm in &filtered {
        let _ = check_and_track_running(root, gm, running);
    }
    let active_count = running.borrow().len();

    // Application du tri choisi
    match sort_ord {
        crate::config::SortOrder::Added => {}
        crate::config::SortOrder::Alpha => {
            filtered.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        }
        crate::config::SortOrder::RunningFirst => {
            let rb = running.borrow();
            filtered.sort_by(|a, b| {
                let ra = rb.contains_key(&a.exe.to_string_lossy().into_owned());
                let rb_flag = rb.contains_key(&b.exe.to_string_lossy().into_owned());
                rb_flag
                    .cmp(&ra)
                    .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            });
        }
        crate::config::SortOrder::Metacritic => {
            filtered.sort_by(|a, b| {
                let sa = crate::metadata::load_cached(root, &a.exe)
                    .and_then(|m| m.metacritic)
                    .unwrap_or(0);
                let sb = crate::metadata::load_cached(root, &b.exe)
                    .and_then(|m| m.metacritic)
                    .unwrap_or(0);
                sb.cmp(&sa)
                    .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            });
        }
    }

    VIEW_STATE.with(|slot| {
        if let Some(vs) = slot.borrow().as_ref() {
            let plural = if total_games > 1 { "jeux" } else { "jeu" };
            if active_count > 0 {
                vs.stats_lbl
                    .set_label(&format!("{total_games} {plural}  •  ● {active_count} en cours"));
                if let Some(pill) = vs.stats_lbl.parent() {
                    pill.add_css_class("stats-pill-active");
                }
            } else {
                vs.stats_lbl.set_label(&format!("{total_games} {plural}"));
                if let Some(pill) = vs.stats_lbl.parent() {
                    pill.remove_css_class("stats-pill-active");
                }
            }

            if filtered.is_empty() {
                if total_games == 0 {
                    vs.empty_title.set_label("Aucun jeu dans votre bibliothèque");
                    vs.empty_sub.set_label(
                        "Cliquez sur « 🔍 Rechercher un jeu » pour scanner Steam, Heroic, Lutris ou Bottles, ou ajoutez un fichier .exe.",
                    );
                } else {
                    vs.empty_title
                        .set_label(&format!("Aucun jeu ne correspond à « {} »", query));
                    vs.empty_sub
                        .set_label("Effacez le champ de recherche pour réafficher toute votre bibliothèque.");
                }
                vs.stack.set_visible_child_name("empty");
                return;
            }

            match mode {
                crate::config::ViewMode::Grid => {
                    let mut built = Vec::with_capacity(filtered.len());
                    for gm in &filtered {
                        built.push(make_grid_card(
                            gm, root, scale, games, list, status, rows, running,
                        ));
                    }
                    let cols = compute_grid_cols(vs.grid_scroll.width(), scale);
                    vs.grid_cols.set(cols);
                    repack_grid_rows(&vs.grid_box, &built, cols);
                    *vs.grid_cards.borrow_mut() = built;
                    vs.stack.set_visible_child_name("grid");
                }
                crate::config::ViewMode::List => {
                    for gm in &filtered {
                        let row = game_row(gm, root, games, list, status, rows, running);
                        list.append(&row);
                        rows.borrow_mut().push(row);
                    }
                    vs.stack.set_visible_child_name("list");
                }
            }
        } else {
            for gm in &filtered {
                let row = game_row(gm, root, games, list, status, rows, running);
                list.append(&row);
                rows.borrow_mut().push(row);
            }
        }
    });
}

fn check_and_track_running(
    root: &crate::config::AppRoot,
    game: &crate::config::Game,
    running: &Running,
) -> bool {
    let key_str = game.exe.to_string_lossy().into_owned();
    if running.borrow().contains_key(&key_str) {
        return true;
    }
    let pfx_dir = root.game_prefix(&game.exe);
    if pfx_dir.exists() && crate::prefix::game_process_running(&pfx_dir, &game.exe) {
        running.borrow_mut().insert(
            key_str,
            (
                0,
                None,
                std::time::Instant::now() - std::time::Duration::from_secs(30),
            ),
        );
        true
    } else {
        false
    }
}

#[allow(clippy::too_many_arguments)]
fn make_grid_card(
    game: &crate::config::Game,
    root: &crate::config::AppRoot,
    scale: crate::config::GridScale,
    games: &Rc<RefCell<crate::config::GameList>>,
    list: &ListBox,
    status: &Label,
    rows: &Rows,
    running: &Running,
) -> GtkBox {
    let is_running = check_and_track_running(root, game, running);

    let on_refresh: Rc<dyn Fn()> = {
        let (l, g, r, st, rw, rn) = (
            list.clone(),
            games.clone(),
            root.clone(),
            status.clone(),
            rows.clone(),
            running.clone(),
        );
        Rc::new(move || refresh(&l, &g, &r, &st, &rw, &rn))
    };

    let on_launch = {
        let (r, g0, st, g2, rn, on_st) = (
            root.clone(),
            game.clone(),
            status.clone(),
            games.clone(),
            running.clone(),
            on_refresh.clone(),
        );
        Box::new(move |sel_proton: Option<PathBuf>, sel_trainer: Option<PathBuf>| {
            prelaunch_direct(
                &r,
                &g0,
                sel_proton,
                sel_trainer,
                &st,
                &g2,
                &rn,
                false,
                on_st.clone(),
            );
        })
    };

    let on_launch_wemod = {
        let (r, g0, st, g2, rn, on_st) = (
            root.clone(),
            game.clone(),
            status.clone(),
            games.clone(),
            running.clone(),
            on_refresh.clone(),
        );
        Box::new(move |sel_proton: Option<PathBuf>, btn: &Button| {
            if crate::wemod::is_installed(&r) {
                prelaunch_direct(
                    &r,
                    &g0,
                    sel_proton,
                    None,
                    &st,
                    &g2,
                    &rn,
                    true,
                    on_st.clone(),
                );
            } else {
                let parent_win = btn.root().and_then(|rt| rt.downcast::<Window>().ok());
                crate::ui_wemod::open_wemod_missing_dialog(
                    parent_win.as_ref(),
                    &r,
                    &g0.name,
                    &st,
                    on_st.clone(),
                    None,
                );
            }
        })
    };

    let on_stop = {
        let (r, g0, st, rn, on_st) = (
            root.clone(),
            game.clone(),
            status.clone(),
            running.clone(),
            on_refresh.clone(),
        );
        Box::new(move || {
            let pfx = r.game_prefix(&g0.exe);
            let key = g0.exe.to_string_lossy().into_owned();
            if let Some((gpid, tpid, _)) = rn.borrow_mut().remove(&key) {
                crate::prefix::stop_prefix(&pfx, g0.proton.as_deref().map(std::path::Path::new));
                if gpid > 0 {
                    crate::prefix::stop(gpid);
                }
                if let Some(tp) = tpid {
                    crate::prefix::stop(tp);
                }
            } else {
                crate::prefix::stop_prefix(&pfx, g0.proton.as_deref().map(std::path::Path::new));
            }
            st.set_label(&format!("« {} » arrêté.", g0.name));
            (on_st)();
        })
    };

    let on_info: Rc<dyn Fn()> = {
        let (r, g0, on_ref) = (root.clone(), game.clone(), on_refresh.clone());
        Rc::new(move || {
            let cb = on_ref.clone();
            crate::ui_metadata::open_info_window(&r, &g0, move || (cb)());
        })
    };

    let on_edit = {
        let (r, g0, g2, l2, st, rw, rn) = (
            root.clone(),
            game.clone(),
            games.clone(),
            list.clone(),
            status.clone(),
            rows.clone(),
            running.clone(),
        );
        Box::new(move || open_edit_game_window(&r, &g0, &g2, &l2, &st, &rw, &rn))
    };

    let on_open_game_dir = {
        let exe = game.exe.clone();
        let st = status.clone();
        Box::new(move || {
            if let Some(dir) = exe.parent() {
                open_folder_in_file_manager(dir, &st);
            }
        })
    };

    let on_open_prefix_dir = {
        let pfx = root.game_prefix(&game.exe);
        let st = status.clone();
        Box::new(move || open_folder_in_file_manager(&pfx, &st))
    };

    let on_download_trainer = {
        let r = root.clone();
        let n = game.name.clone();
        let key = root.resolve_game_key(&game.exe);
        let (st, l2, g2, rw, rn) = (
            status.clone(),
            list.clone(),
            games.clone(),
            rows.clone(),
            running.clone(),
        );
        Box::new(move |btn: &Button| {
            btn.set_sensitive(false);
            st.set_label(&format!(
                "Téléchargement du trainer FLiNG pour « {} » en cours…",
                n
            ));
            spawn_trainer_download(
                r.clone(),
                key.clone(),
                n.clone(),
                l2.clone(),
                g2.clone(),
                st.clone(),
                rw.clone(),
                rn.clone(),
                Some(btn.clone()),
            );
        })
    };

    let on_find_trainer = {
        let (r, g0, g2, l2, st, rw, rn) = (
            root.clone(),
            game.clone(),
            games.clone(),
            list.clone(),
            status.clone(),
            rows.clone(),
            running.clone(),
        );
        Box::new(move || open_trainer_search_window(&r, &g0, &g2, &l2, &st, &rw, &rn))
    };

    let on_sync = {
        let (r, g0, g2, l2, st, rw, rn) = (
            root.clone(),
            game.clone(),
            games.clone(),
            list.clone(),
            status.clone(),
            rows.clone(),
            running.clone(),
        );
        Box::new(move || open_sync_window(&r, &g0, &g2, &l2, &st, &rw, &rn))
    };

    let on_log = {
        let (r, g0) = (root.clone(), game.clone());
        Box::new(move || open_log_window(&r, &g0))
    };

    let on_launch_opts = {
        let (r, g0, g2, l2, st, rw, rn) = (
            root.clone(),
            game.clone(),
            games.clone(),
            list.clone(),
            status.clone(),
            rows.clone(),
            running.clone(),
        );
        Box::new(move || open_launch_options_window(&r, &g0, &g2, &l2, &st, &rw, &rn))
    };

    let on_remove = {
        let (r, g0, g2, st, l2, rw, rn) = (
            root.clone(),
            game.clone(),
            games.clone(),
            status.clone(),
            list.clone(),
            rows.clone(),
            running.clone(),
        );
        Box::new(move || {
            let key = g0.exe.to_string_lossy().into_owned();
            let pfx = r.game_prefix(&g0.exe);
            if let Some((gpid, tpid, _)) = rn.borrow_mut().remove(&key) {
                crate::prefix::stop_prefix(&pfx, g0.proton.as_deref().map(std::path::Path::new));
                if gpid > 0 {
                    crate::prefix::stop(gpid);
                }
                if let Some(tp) = tpid {
                    crate::prefix::stop(tp);
                }
            }
            {
                let mut gb = g2.borrow_mut();
                if let Some(pos) = (0..gb.games.len())
                    .rev()
                    .find(|i| gb.games[*i].exe == g0.exe)
                {
                    let _ = gb.remove(pos);
                    let _ = gb.save(&r);
                }
            }
            st.set_label("Jeu retiré de la liste.");
            refresh(&l2, &g2, &r, &st, &rw, &rn);
        })
    };

    crate::ui_grid::build_grid_card(
        game,
        root,
        scale,
        is_running,
        crate::ui_grid::GridCardActions {
            on_launch,
            on_launch_wemod,
            on_stop,
            on_info,
            on_edit,
            on_open_game_dir,
            on_open_prefix_dir,
            on_download_trainer,
            on_find_trainer,
            on_sync,
            on_log,
            on_launch_opts,
            on_remove,
            on_refresh,
        },
    )
}

/// Ligne = nom + chemin + menu Proton + menu Trainer (si plusieurs) +
/// boutons (Lancer / Arrêter / Trainer / Retirer).
#[allow(deprecated)] // append_text + active/set_active dépréciés sous v4_10, sans alternative simple
fn game_row(
    game: &crate::config::Game,
    root: &crate::config::AppRoot,
    games: &Rc<RefCell<crate::config::GameList>>,
    list: &ListBox,
    status: &Label,
    rows: &Rows,
    running: &Running,
) -> GtkBox {
    let is_running = check_and_track_running(root, game, running);

    let row = GtkBox::new(Orientation::Horizontal, 12);
    row.add_css_class("game-card");
    if is_running {
        row.add_css_class("game-card-running");
    }
    row.set_margin_top(2);
    row.set_margin_bottom(2);

    // ---------- icône « modifier » devant l'entrée du jeu ----------
    let edit_btn = Button::default();
    edit_btn.set_child(Some(&Image::from_icon_name("document-edit-symbolic")));
    edit_btn.set_valign(gtk4::Align::Center);
    edit_btn.add_css_class("flat");
    edit_btn.set_tooltip_text(Some(
        "Modifier le titre du jeu et/ou le chemin de l'exécutable",
    ));
    edit_btn.connect_clicked({
        let r = root.clone();
        let g = game.clone();
        let g2 = games.clone();
        let l2 = list.clone();
        let st = status.clone();
        let rw = rows.clone();
        let rn = running.clone();
        move |_| {
            open_edit_game_window(&r, &g, &g2, &l2, &st, &rw, &rn);
        }
    });

    let cover = crate::ui_metadata::cover_widget(root, &game.exe);

    let vbox = GtkBox::new(Orientation::Vertical, 3);
    vbox.set_valign(gtk4::Align::Center);
    let name = Label::new(Some(&game.name));
    name.set_xalign(0.0);
    name.set_hexpand(true);
    name.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    name.add_css_class("game-title");
    let cached_meta = crate::metadata::load_cached(root, &game.exe);
    if let Some(ref meta) = cached_meta {
        if !meta.short_description.is_empty() {
            name.set_tooltip_text(Some(&format!("{}\n\n{}", game.name, meta.short_description)));
        } else {
            name.set_tooltip_text(Some(&game.name));
        }
    } else {
        name.set_tooltip_text(Some(&game.name));
    }
    vbox.append(&name);

    if let Some(ref meta) = cached_meta {
        if let Some(sub) = crate::ui_metadata::subtitle_summary(meta) {
            let sub_lbl = Label::new(Some(&sub));
            sub_lbl.set_xalign(0.0);
            sub_lbl.set_hexpand(true);
            sub_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
            sub_lbl.add_css_class("dim-label");
            sub_lbl.set_tooltip_text(Some(&sub));
            vbox.append(&sub_lbl);
        }
    } else {
        let (l_c, g_c, r_c, st_c, rw_c, rn_c) = (
            list.clone(),
            games.clone(),
            root.clone(),
            status.clone(),
            rows.clone(),
            running.clone(),
        );
        crate::ui_metadata::ensure_game_metadata_async(root.clone(), game.clone(), move |res| {
            if res.is_ok() {
                refresh(&l_c, &g_c, &r_c, &st_c, &rw_c, &rn_c);
            }
        });
    }

    let path = Label::new(Some(&game.exe.display().to_string()));
    path.set_xalign(0.0);
    path.set_hexpand(true);
    path.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    path.add_css_class("dim-label");
    path.set_tooltip_text(Some(&game.exe.display().to_string()));
    vbox.append(&path);

    // ---------- menu Proton du jeu (Auto = détection automatique) ----------
    let proton_paths = crate::prefix::list_proton();
    let mut proton_labels: Vec<String> = vec!["Proton : auto".to_string()];
    for p in &proton_paths {
        let label = match p.parent().and_then(|d| d.file_name()) {
            Some(n) if n != "bin" => n.to_string_lossy().into_owned(),
            _ => p.to_string_lossy().into_owned(),
        };
        proton_labels.push(label);
    }
    let proton_refs: Vec<&str> = proton_labels.iter().map(|s| s.as_str()).collect();
    let proton_combo = DropDown::from_strings(&proton_refs);
    let saved = game.proton.as_deref();
    let initial = saved
        .and_then(|sel| proton_paths.iter().position(|p| p.to_str() == Some(sel)))
        .map(|pos| pos as u32 + 1);
    proton_combo.set_selected(initial.unwrap_or(0));
    proton_combo.set_tooltip_text(Some("Proton utilisé pour lancer ce jeu"));
    let proton_box = GtkBox::new(Orientation::Vertical, 2);
    proton_box.set_valign(gtk4::Align::Center);
    let pl = Label::new(Some("Proton"));
    pl.set_halign(gtk4::Align::Start);
    pl.add_css_class("field-caption");
    proton_box.append(&pl);
    proton_box.append(&proton_combo);

    // ---------- menu Trainer (seulement si plusieurs exécutables) ----------
    let trainers = crate::trainer::list_trainers(root, &game.exe);
    let mut trainer_combo: Option<DropDown> = None;
    let mut trainer_box: Option<GtkBox> = None;
    if trainers.len() >= 2 {
        let tlabels: Vec<String> = trainers.iter()
            .map(|t| trainer_label(&t.file_name()
                .map(|x| x.to_string_lossy().into_owned())
                .unwrap_or_else(|| t.to_string_lossy().into_owned())))
            .collect();
        let trefs: Vec<&str> = tlabels.iter().map(|s| s.as_str()).collect();
        let tcombo = DropDown::from_strings(&trefs);
        let latest = crate::trainer::find_latest_trainer(root, &game.exe);
        let idx = latest.as_ref().and_then(|l| trainers.iter().position(|t| t == l));
        tcombo.set_selected(idx.map(|i| i as u32).unwrap_or(0));
        tcombo.set_tooltip_text(Some(&format!(
            "Trainer lancé avec le jeu\n{}",
            trainers.iter()
                .map(|t| t.file_name().map(|x| x.to_string_lossy().into_owned())
                    .unwrap_or_else(|| t.to_string_lossy().into_owned()))
                .collect::<Vec<_>>().join("\n")
        )));
        let tbox = GtkBox::new(Orientation::Vertical, 2);
        tbox.set_valign(gtk4::Align::Center);
        let tl = Label::new(Some("Trainer"));
        tl.set_halign(gtk4::Align::Start);
        tl.add_css_class("field-caption");
        tbox.append(&tl);
        tbox.append(&tcombo);
        trainer_box = Some(tbox);
        trainer_combo = Some(tcombo);
    }

    let launch_btn = Button::default();
    let lb = Label::new(Some("▶ Lancer"));
    launch_btn.set_child(Some(&lb));
    launch_btn.add_css_class("btn-launch-green");
    launch_btn.set_valign(gtk4::Align::Center);
    launch_btn.set_tooltip_text(Some("Lancer le jeu (et son trainer FLiNG s'il est présent)"));
    launch_btn.set_visible(!is_running);

    let wemod_launch_btn = Button::default();
    let wlbl = Label::new(Some("⚡ Lancer avec WeMod"));
    wemod_launch_btn.set_child(Some(&wlbl));
    wemod_launch_btn.add_css_class("btn-wemod-blue");
    wemod_launch_btn.set_valign(gtk4::Align::Center);
    wemod_launch_btn.set_tooltip_text(Some(
        "Lancer ce jeu avec WeMod dans son préfixe Proton dédié",
    ));
    wemod_launch_btn.set_visible(!is_running);

    let running_badge = Label::new(Some("● En cours"));
    running_badge.add_css_class("badge-running");
    running_badge.set_valign(gtk4::Align::Center);
    running_badge.set_visible(is_running);

    let stop_btn = Button::default();
    let sb = Label::new(Some("■ Arrêter"));
    stop_btn.set_child(Some(&sb));
    stop_btn.add_css_class("btn-stop-red");
    stop_btn.set_valign(gtk4::Align::Center);
    stop_btn.set_tooltip_text(Some("Arrêter le jeu et tous les processus de son préfixe"));
    stop_btn.set_visible(is_running);

    // Menu « Options » de la ligne : regroupe Infos, trainers FLiNG, Sync,
    // Logs, options de lancement et Retirer.
    let options_btn = MenuButton::builder().label("⚙ Options").build();
    options_btn.set_valign(gtk4::Align::Center);
    options_btn.set_tooltip_text(Some(
        "Options du jeu : fiche infos, trainers FLiNG, synchro des sauvegardes, logs et retrait",
    ));
    let options_pop = Popover::new();
    let options_box = GtkBox::new(Orientation::Vertical, 4);
    options_box.set_margin_start(6);
    options_box.set_margin_end(6);
    options_box.set_margin_top(6);
    options_box.set_margin_bottom(6);

    let info_btn = Button::with_label("ℹ Infos");
    info_btn.set_tooltip_text(Some(
        "Fiche détaillée du jeu : jaquette, synopsis en français, studio, genres, Metacritic",
    ));
    info_btn.connect_clicked({
        let r = root.clone();
        let g = game.clone();
        let g2 = games.clone();
        let l2 = list.clone();
        let st = status.clone();
        let rw = rows.clone();
        let rn = running.clone();
        move |_| {
            let (l_c, g_c, r_c, st_c, rw_c, rn_c) = (
                l2.clone(),
                g2.clone(),
                r.clone(),
                st.clone(),
                rw.clone(),
                rn.clone(),
            );
            crate::ui_metadata::open_info_window(&r, &g, move || {
                refresh(&l_c, &g_c, &r_c, &st_c, &rw_c, &rn_c);
            });
        }
    });

    let trainer_btn = Button::default();
    let tb = Label::new(Some("⬇ Trainer"));
    trainer_btn.set_child(Some(&tb));

    let find_btn = Button::default();
    let fbl = Label::new(Some("🔎 Trainer"));
    find_btn.set_child(Some(&fbl));
    find_btn.set_tooltip_text(Some("Chercher un autre trainer sur FLiNG (si le mauvais a été téléchargé)"));

    let sync_btn = Button::with_label("🔄 Sync");
    sync_btn.set_tooltip_text(Some("Synchro des sauvegardes Steam : pull au lancement, push à la fermeture (réglable par jeu)"));

    let log_btn = Button::with_label("📜 Log");
    log_btn.set_tooltip_text(Some("Ouvrir le log de lancement du jeu (Proton/Wine, erreurs, distribution)"));
    log_btn.connect_clicked({
        let r = root.clone();
        let g = game.clone();
        move |_| {
            open_log_window(&r, &g);
        }
    });

    let launch_opts_btn = Button::with_label("🎛 Options de lancement");
    launch_opts_btn.set_tooltip_text(Some("Arguments passés au jeu au lancement (ex. : -windowed -nosplash)"));
    launch_opts_btn.connect_clicked({
        let r = root.clone();
        let g = game.clone();
        let g2 = games.clone();
        let l2 = list.clone();
        let st = status.clone();
        let rw = rows.clone();
        let rn = running.clone();
        move |_| {
            open_launch_options_window(&r, &g, &g2, &l2, &st, &rw, &rn);
        }
    });

    let remove_btn = Button::default();
    remove_btn.set_hexpand(true);
    let rb_box = GtkBox::new(Orientation::Horizontal, 4);
    let rb_icon = Image::from_icon_name("list-remove-symbolic");
    rb_box.append(&rb_icon);
    let rb = Label::new(Some("Retirer"));
    rb.set_margin_start(6);
    rb_box.append(&rb);
    remove_btn.set_child(Some(&rb_box));

    let refresh_row_cb: Rc<dyn Fn()> = {
        let l_c = list.clone();
        let g_c = games.clone();
        let r_c = root.clone();
        let st_c = status.clone();
        let rw_c = rows.clone();
        let rn_c = running.clone();
        Rc::new(move || {
            refresh(&l_c, &g_c, &r_c, &st_c, &rw_c, &rn_c);
        })
    };

    // ---------- Lancer : jeu (+ trainer choisi) dans son préfixe ----------
    launch_btn.connect_clicked({
        let r = root.clone();
        let g0 = game.clone();
        let st = status.clone();
        let g2 = games.clone();
        let rn = running.clone();
        let pp = proton_paths.clone();
        let pc = proton_combo.clone();
        let tc = trainer_combo.clone();
        let trs = trainers.clone();
        let on_state = refresh_row_cb.clone();
        move |_| {
            prelaunch(
                &r,
                &g0,
                &st,
                &g2,
                &rn,
                &tc,
                &trs,
                &pp,
                &pc,
                false,
                on_state.clone(),
            );
        }
    });

    // ---------- Lancer avec WeMod : direct si installé, sinon guide vers l'installation ----------
    wemod_launch_btn.connect_clicked({
        let r = root.clone();
        let g0 = game.clone();
        let st = status.clone();
        let g2 = games.clone();
        let rn = running.clone();
        let pp = proton_paths.clone();
        let pc = proton_combo.clone();
        let on_state = refresh_row_cb.clone();
        move |btn| {
            if crate::wemod::is_installed(&r) {
                prelaunch(
                    &r,
                    &g0,
                    &st,
                    &g2,
                    &rn,
                    &None,
                    &[],
                    &pp,
                    &pc,
                    true,
                    on_state.clone(),
                );
            } else {
                let parent_win = btn.root().and_then(|rt| rt.downcast::<Window>().ok());
                crate::ui_wemod::open_wemod_missing_dialog(
                    parent_win.as_ref(),
                    &r,
                    &g0.name,
                    &st,
                    on_state.clone(),
                    None,
                );
            }
        }
    });

    // ---------- Arrêter : tue tous les processus du préfixe du jeu ----------
    stop_btn.connect_clicked({
        let rn = running.clone();
        let st = status.clone();
        let exe = game.exe.clone();
        let g0 = game.clone();
        let r = root.clone();
        let on_state = refresh_row_cb.clone();
        move |_| {
            let pfx = r.game_prefix(&exe);
            let proton = g0.proton.clone();
            let key = exe.to_string_lossy().into_owned();
            match rn.borrow_mut().remove(&key) {
                Some((gpid, tpid, _)) => {
                    // Le pid du wrapper proton meurt tout de suite et chaque
                    // processus Wine est dans sa propre session : on arrête
                    // via wineserver -k + balayage /proc du préfixe.
                    crate::prefix::stop_prefix(&pfx, proton.as_deref().map(std::path::Path::new));
                    if gpid > 0 {
                        crate::prefix::stop(gpid);
                    }
                    if let Some(tp) = tpid {
                        crate::prefix::stop(tp);
                    }
                    st.set_label(&format!("« {} » arrêté (processus du préfixe terminés).", g0.name));
                }
                None => {
                    crate::prefix::stop_prefix(&pfx, proton.as_deref().map(std::path::Path::new));
                    st.set_label(&format!("« {} » arrêté.", g0.name));
                }
            }
            (on_state)();
        }
    });

    // ---------- Trainer : (re-)télécharge en tâche de fond puis rafraîchit ----------
    trainer_btn.connect_clicked({
        let r = root.clone();
        let n = game.name.clone();
        // dossier trainer indexé sur la clé du jeu (cohérent avec list_trainers),
        // recherche FLiNG sur le nom d'affichage du jeu
        let key = root.resolve_game_key(&game.exe);
        let st = status.clone();
        let l2 = list.clone();
        let g2 = games.clone();
        let rw = rows.clone();
        let rn = running.clone();
        let tb_c = trainer_btn.clone();
        move |_| {
            tb_c.set_sensitive(false);
            st.set_label(&format!(
                "Téléchargement du trainer FLiNG pour « {} » en cours…",
                n
            ));
            spawn_trainer_download(
                r.clone(),
                key.clone(),
                n.clone(),
                l2.clone(),
                g2.clone(),
                st.clone(),
                rw.clone(),
                rn.clone(),
                Some(tb_c.clone()),
            );
        }
    });

    // ---------- 🔎 Trainer : choisir le bon sur FLiNG ----------
    find_btn.connect_clicked({
        let r = root.clone();
        let g = game.clone();
        let g2 = games.clone();
        let l2 = list.clone();
        let st = status.clone();
        let rw = rows.clone();
        let rn = running.clone();
        move |_| {
            open_trainer_search_window(&r, &g, &g2, &l2, &st, &rw, &rn);
        }
    });

    // ---------- 🔄 Sync : régler la synchro des sauvegardes Steam ----------
    sync_btn.connect_clicked({
        let r = root.clone();
        let g = game.clone();
        let g2 = games.clone();
        let l2 = list.clone();
        let st = status.clone();
        let rw = rows.clone();
        let rn = running.clone();
        move |_| {
            open_sync_window(&r, &g, &g2, &l2, &st, &rw, &rn);
        }
    });

    // ---------- Retirer : arrête d'abord d'éventuels processus ----------
    remove_btn.connect_clicked({
        let r = root.clone();
        let exe = game.exe.clone();
        let g0 = game.clone();
        let g2 = games.clone();
        let st = status.clone();
        let l2 = list.clone();
        let rows_l = rows.clone();
        let rn = running.clone();
        move |_| {
            let key = exe.to_string_lossy().into_owned();
            let pfx = r.game_prefix(&exe);
            let proton = g0.proton.clone();
            if let Some((gpid, tpid, _)) = rn.borrow_mut().remove(&key) {
                crate::prefix::stop_prefix(&pfx, proton.as_deref().map(std::path::Path::new));
                if gpid > 0 {
                    crate::prefix::stop(gpid);
                }
                if let Some(tp) = tpid {
                    crate::prefix::stop(tp);
                }
            }
            {
                let mut gb = g2.borrow_mut();
                if let Some(pos) = (0..gb.games.len())
                    .rev()
                    .find(|i| &gb.games[*i].exe == &exe)
                {
                    let _ = gb.remove(pos);
                    let _ = gb.save(&r);
                }
            }
            st.set_label("Jeu retiré de la liste.");
            refresh(&l2, &g2, &r, &st, &rows_l, &rn);
        }
    });

    let open_dir_btn = Button::with_label("📂 Dossier du jeu");
    open_dir_btn.set_tooltip_text(Some("Ouvrir le dossier d'installation du jeu"));
    open_dir_btn.connect_clicked({
        let exe = game.exe.clone();
        let st = status.clone();
        move |_| {
            if let Some(d) = exe.parent() {
                open_folder_in_file_manager(d, &st);
            }
        }
    });

    let open_pfx_btn = Button::with_label("📁 Préfixe Proton");
    open_pfx_btn.set_tooltip_text(Some("Ouvrir le dossier du préfixe isolé de ce jeu"));
    open_pfx_btn.connect_clicked({
        let pfx = root.game_prefix(&game.exe);
        let st = status.clone();
        move |_| open_folder_in_file_manager(&pfx, &st)
    });

    // Construction du menu Options.
    options_box.append(&info_btn);
    options_box.append(&open_dir_btn);
    options_box.append(&open_pfx_btn);
    options_box.append(&trainer_btn);
    options_box.append(&find_btn);
    options_box.append(&sync_btn);
    options_box.append(&log_btn);
    options_box.append(&launch_opts_btn);
    options_box.append(&remove_btn);
    options_pop.set_child(Some(&options_box));
    options_btn.set_popover(Some(&options_pop));

    for b in [
        &info_btn,
        &open_dir_btn,
        &open_pfx_btn,
        &trainer_btn,
        &find_btn,
        &sync_btn,
        &log_btn,
        &launch_opts_btn,
        &remove_btn,
    ] {
        b.set_halign(gtk4::Align::Fill);
        close_popover_on_click(b, &options_pop);
    }

    row.append(&cover);
    row.append(&edit_btn);
    row.append(&vbox);
    if let Some(tb) = &trainer_box {
        row.append(tb);
    }
    row.append(&proton_box);
    row.append(&launch_btn);
    row.append(&wemod_launch_btn);
    row.append(&running_badge);
    row.append(&stop_btn);
    row.append(&options_btn);
    vbox.set_vexpand(true);
    row
}

/// Met à jour le libellé d'affichage des dossiers de sauvegarde synchronisés.
fn refresh_sync_display(display: &Label, paths: &Rc<RefCell<Vec<String>>>) {
    let ps = paths.borrow();
    let disp = if ps.is_empty() {
        "(aucun — détection automatique au lancement)".to_string()
    } else {
        ps.join("\n")
    };
    display.set_label(&disp);
}

// ============================================================================
// Fenêtre « Log du jeu » : affiche logs/<slug>.log (sortie Proton/Wine + en-tête
// version du lanceur, distribution et version, Proton utilisé) avec un bouton
// pour copier tout le contenu dans le presse-papier.
// ============================================================================
fn open_log_window(root: &crate::config::AppRoot, game: &crate::config::Game) {
    let log_path = root.game_log(&game.exe);
    let win = Window::new();
    win.set_title(Some(&format!("Log — {}", game.name)));
    win.set_default_size(900, 600);

    let content = GtkBox::new(Orientation::Vertical, 10);
    content.set_margin_start(14);
    content.set_margin_end(14);
    content.set_margin_top(12);
    content.set_margin_bottom(12);

    let head = Label::new(Some(&format!(
        "Journal de lancement : {}",
        log_path.display()
    )));
    head.set_xalign(0.0);
    head.set_wrap(true);
    head.set_selectable(true);
    head.add_css_class("dim-label");

    let text_view = TextView::new();
    text_view.set_editable(false);
    text_view.set_cursor_visible(false);
    text_view.set_monospace(true);
    text_view.set_wrap_mode(gtk4::WrapMode::WordChar);

    let scroll = ScrolledWindow::default();
    scroll.set_vexpand(true);
    scroll.set_hexpand(true);
    scroll.set_child(Some(&text_view));

    let result = Label::default();
    result.set_xalign(0.0);
    result.set_wrap(true);
    result.set_hexpand(true);

    let copy_btn = Button::with_label("📋 Copier dans le presse-papier");
    copy_btn.set_tooltip_text(Some("Copier tout le contenu du log"));
    let refresh_btn = Button::with_label("🔄 Rafraîchir");
    let close_btn = Button::with_label("Fermer");

    fill_log(&log_path, &text_view, &result);

    refresh_btn.connect_clicked({
        let p = log_path.clone();
        let tv = text_view.clone();
        let res = result.clone();
        move |_| {
            fill_log(&p, &tv, &res);
        }
    });

    copy_btn.connect_clicked({
        let tv = text_view.clone();
        let res = result.clone();
        move |_| {
            let buf = tv.buffer();
            let text = buf
                .text(&buf.start_iter(), &buf.end_iter(), false)
                .to_string();
            if text.trim().is_empty() || text.starts_with("(aucun log") || text.starts_with("(log vide") {
                res.set_label("Rien à copier pour l'instant — lance le jeu d'abord.");
            } else if copy_to_clipboard(&text) {
                res.set_label(&format!(
                    "✓ Log copié dans le presse-papier ({} caractères).",
                    text.chars().count()
                ));
            } else {
                res.set_label("Impossible de copier (presse-papier indisponible).");
            }
        }
    });

    close_btn.connect_clicked({
        let w = win.clone();
        move |_| w.close()
    });

    let hbar = GtkBox::new(Orientation::Horizontal, 8);
    hbar.append(&copy_btn);
    hbar.append(&refresh_btn);
    hbar.append(&result);
    hbar.append(&close_btn);

    content.append(&head);
    content.append(&scroll);
    content.append(&hbar);
    win.set_child(Some(&content));
    win.present();
}

/// Charge (ou recharge) le fichier de log dans le TextView.
fn fill_log(path: &std::path::Path, tv: &TextView, result: &Label) {
    let txt = std::fs::read_to_string(path).unwrap_or_default();
    let buf = tv.buffer();
    if txt.trim().is_empty() {
        let msg = if path.exists() {
            "(log vide — relance le jeu pour l'alimenter.)".to_string()
        } else {
            format!(
                "(aucun log pour l'instant — lance le jeu : le journal sera créé dans {})",
                path.display()
            )
        };
        buf.set_text(&msg);
        result.set_label("Aucun log à copier pour le moment.");
    } else {
        buf.set_text(&txt);
        result.set_label(&format!(
            "{} caractères — bouton « Copier » pour tout copier.",
            txt.chars().count()
        ));
    }
}

// ============================================================================
// Fenêtre « Synchro Steam » : activer/désactiver la synchro par jeu, afficher
// les dossiers détectés, en ajouter via l'explorateur de fichiers ou PCGamingWiki.
// ============================================================================
fn open_sync_window(
    root: &crate::config::AppRoot,
    game: &crate::config::Game,
    games: &Rc<RefCell<crate::config::GameList>>,
    list: &ListBox,
    status: &Label,
    rows: &Rows,
    running: &Running,
) {
    let win = Window::new();
    win.set_title(Some(&format!("Synchro Steam — {}", game.name)));
    win.set_default_size(620, 460);

    let content = GtkBox::new(Orientation::Vertical, 10);
    content.set_margin_start(14);
    content.set_margin_end(14);
    content.set_margin_top(12);
    content.set_margin_bottom(12);

    // Activation / désactivation
    let sync_combo = DropDown::from_strings(&["Sync Steam : Désactivée", "Sync Steam : Activée"]);
    sync_combo.set_selected(u32::from(game.sync_steam));
    sync_combo.set_tooltip_text(Some("Pull Steam → lanceur au lancement, push lanceur → Steam à la fermeture"));

    // Préfixe Steam résolu (info)
    let launcher_pfx = crate::sync::effective_pfx(&root.game_prefix(&game.exe));
    let steam_info = match crate::sync::resolve_steam_prefix(&game.exe) {
        Some(sp) => format!("Préfixe Steam : {}", sp.display()),
        None => "Aucun préfixe Steam trouvé pour ce jeu (hors Steam ?).".to_string(),
    };
    let steam_lbl = Label::new(Some(&steam_info));
    steam_lbl.set_halign(gtk4::Align::Start);
    steam_lbl.set_wrap(true);

    // Détection automatique (info)
    let detected = crate::sync::detect_save_folders(&launcher_pfx);
    let det_info = if detected.is_empty() {
        "Détection auto : rien trouvé (ajoute un dossier ou utilise PCGamingWiki).".to_string()
    } else {
        format!("Détection auto : {}", detected.join(" — "))
    };
    let det_lbl = Label::new(Some(&det_info));
    det_lbl.set_halign(gtk4::Align::Start);
    det_lbl.set_wrap(true);

    // Dossiers confirmés (relatifs au préfixe)
    let paths: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(game.save_paths.clone()));
    let paths_title = Label::new(Some("Dossiers de sauvegarde à synchroniser (relatifs au préfixe) :"));
    paths_title.set_halign(gtk4::Align::Start);
    let display = Label::new(Some(""));
    display.set_halign(gtk4::Align::Start);
    display.set_wrap(true);
    refresh_sync_display(&display, &paths);

    // Actions : explorateur + PCGamingWiki + tout effacer
    let bar = GtkBox::new(Orientation::Horizontal, 8);

    let pick_btn = Button::with_label("📁 Parcourir…");
    pick_btn.set_tooltip_text(Some("Choisir un dossier de sauvegarde (dans le préfixe du jeu)"));
    let pfx_c = launcher_pfx.clone();
    let paths_p = paths.clone();
    let disp_p = display.clone();
    let st_p = status.clone();
    pick_btn.connect_clicked(move |_| {
        let fdlg = FileDialog::new();
        fdlg.set_title("Choisir le dossier de sauvegarde (dans le préfixe)");
        let pfx2 = pfx_c.clone();
        let paths2 = paths_p.clone();
        let disp2 = disp_p.clone();
        let st2 = st_p.clone();
        fdlg.select_folder(
            Option::<&gtk4::Window>::None,
            Option::<&gtk4::gio::Cancellable>::None,
            move |res| {
                match res {
                    Ok(file) => {
                        if let Some(abs) = file.path() {
                            match abs.strip_prefix(&pfx2) {
                                Ok(rel) => {
                                    let rel = rel.to_string_lossy().into_owned();
                                    {
                                        let mut ps = paths2.borrow_mut();
                                        if !ps.contains(&rel) { ps.push(rel); }
                                    }
                                    refresh_sync_display(&disp2, &paths2);
                                    st2.set_label("Dossier de sauvegarde ajouté.");
                                }
                                Err(_) => st2.set_label("Le dossier doit être dans le préfixe du jeu."),
                            }
                        }
                    }
                    Err(_) => {}
                }
            });
    });

    let wiki_btn = Button::with_label("🌐 PCGamingWiki");
    wiki_btn.set_tooltip_text(Some("Récupérer les chemins de sauvegarde depuis PCGamingWiki (best effort)"));
    let name_w = game.name.clone();
    let paths_w = paths.clone();
    let disp_w = display.clone();
    let st_w = status.clone();
    let wb_c = wiki_btn.clone();
    wiki_btn.connect_clicked(move |_| {
        wb_c.set_sensitive(false);
        wb_c.set_label("⏳ PCGamingWiki…");
        st_w.set_label("Recherche des dossiers de sauvegarde sur PCGamingWiki…");
        let (tx, rx) = std::sync::mpsc::channel::<Vec<String>>();
        let n_thread = name_w.clone();
        std::thread::spawn(move || {
            let found = crate::sync::fetch_wiki_save_paths(&n_thread);
            let _ = tx.send(found);
        });
        let rx = Rc::new(RefCell::new(rx));
        let paths2 = paths_w.clone();
        let disp2 = disp_w.clone();
        let st2 = st_w.clone();
        let wb2 = wb_c.clone();
        gtk4::glib::timeout_add_local(std::time::Duration::from_millis(200), move || {
            use std::sync::mpsc::TryRecvError;
            match rx.borrow_mut().try_recv() {
                Ok(found) => {
                    wb2.set_label("🌐 PCGamingWiki");
                    wb2.set_sensitive(true);
                    if found.is_empty() {
                        st2.set_label("PCGamingWiki : aucun chemin de sauvegarde trouvé pour ce jeu.");
                    } else {
                        {
                            let mut ps = paths2.borrow_mut();
                            for p in &found {
                                if !ps.contains(p) {
                                    ps.push(p.clone());
                                }
                            }
                        }
                        refresh_sync_display(&disp2, &paths2);
                        st2.set_label(&format!(
                            "PCGamingWiki : {} chemin(s) ajouté(s).",
                            found.len()
                        ));
                    }
                    gtk4::glib::ControlFlow::Break
                }
                Err(TryRecvError::Empty) => gtk4::glib::ControlFlow::Continue,
                Err(_) => {
                    wb2.set_label("🌐 PCGamingWiki");
                    wb2.set_sensitive(true);
                    gtk4::glib::ControlFlow::Break
                }
            }
        });
    });

    let clear_btn = Button::with_label("🗑 Tout effacer");
    clear_btn.set_tooltip_text(Some("Retirer tous les dossiers ajoutés manuellement"));
    let paths_cl = paths.clone();
    let disp_cl = display.clone();
    clear_btn.connect_clicked(move |_| {
        paths_cl.borrow_mut().clear();
        refresh_sync_display(&disp_cl, &paths_cl);
    });

    bar.append(&pick_btn);
    bar.append(&wiki_btn);
    bar.append(&clear_btn);

    // Enregistrer / Fermer
    let hbar = GtkBox::new(Orientation::Horizontal, 8);
    let save_btn = Button::with_label("💾 Enregistrer");
    let sc = sync_combo.clone();
    let spaths = paths.clone();
    let exe = game.exe.clone();
    let g2 = games.clone();
    let r = root.clone();
    let st_s = status.clone();
    let l2 = list.clone();
    let rw = rows.clone();
    let rn = running.clone();
    let w_save = win.clone();
    save_btn.connect_clicked(move |_| {
        let sync = sc.selected() == 1;
        let sp = spaths.borrow().clone();
        {
            let mut gb = g2.borrow_mut();
            if let Some(gm) = gb.games.iter_mut().find(|x| x.exe == exe) {
                gm.sync_steam = sync;
                gm.save_paths = sp;
            }
            let _ = gb.save(&r);
        }
        st_s.set_label(if sync { "Synchro Steam activée et enregistrée." } else { "Synchro Steam désactivée." });
        refresh(&l2, &g2, &r, &st_s, &rw, &rn);
        w_save.close();
    });
    let close_btn = Button::with_label("Fermer");
    let w = win.clone();
    close_btn.connect_clicked(move |_| { w.close(); });
    hbar.append(&save_btn);
    hbar.append(&close_btn);

    content.append(&sync_combo);
    content.append(&steam_lbl);
    content.append(&det_lbl);
    content.append(&paths_title);
    content.append(&display);
    content.append(&bar);
    content.append(&hbar);
    win.set_child(Some(&content));
    win.present();
}

// ============================================================================
// Fenêtre « Options de lancement » : champ texte pour les arguments passés au
// jeu au lancement (ajoutés à la ligne de commande de l'exe, bouton Lancer et
// WeMod). Enregistrés dans games.json (champ launch_options).
// ============================================================================
fn open_launch_options_window(
    root: &crate::config::AppRoot,
    game: &crate::config::Game,
    games: &Rc<RefCell<crate::config::GameList>>,
    list: &ListBox,
    status: &Label,
    rows: &Rows,
    running: &Running,
) {
    let win = Window::new();
    win.set_title(Some(&format!("Options de lancement — {}", game.name)));
    win.set_default_size(560, -1);

    let content = GtkBox::new(Orientation::Vertical, 10);
    content.set_margin_start(14);
    content.set_margin_end(14);
    content.set_margin_top(12);
    content.set_margin_bottom(12);

    let head = Label::new(Some(&format!(
        "Options de lancement pour « {} » :\nces arguments sont ajoutés à la ligne de commande du jeu au lancement (bouton « Lancer » et WeMod).",
        game.name
    )));
    head.set_wrap(true);
    head.set_xalign(0.0);
    content.append(&head);

    let entry = Entry::new();
    entry.set_placeholder_text(Some("-windowed -nosplash"));
    entry.set_text(&game.launch_options);
    entry.set_hexpand(true);
    entry.set_tooltip_text(Some(
        "Arguments passés au jeu (ex. : -windowed -nosplash). Les espaces séparent les arguments;\n\
         les guillemets doubles ou simples protègent les valeurs contenant des espaces (ex. : -name \"Mon Jeu\").",
    ));
    content.append(&entry);

    let info = Label::new(Some(
        "Exemples : « -windowed », « -nologo -skipintro », « -screen-width 1920 -screen-height 1080 ».\n\
         Ces options sont aussi notées dans le log de lancement du jeu.",
    ));
    info.set_wrap(true);
    info.set_xalign(0.0);
    info.add_css_class("dim-label");
    content.append(&info);

    let hbar = GtkBox::new(Orientation::Horizontal, 8);
    let save_btn = Button::with_label("💾 Enregistrer");
    let close_btn = Button::with_label("Fermer");

    save_btn.connect_clicked({
        let e = entry.clone();
        let g2 = games.clone();
        let exe = game.exe.clone();
        let r = root.clone();
        let st = status.clone();
        let l2 = list.clone();
        let rw = rows.clone();
        let rn = running.clone();
        let w = win.clone();
        move |_| {
            let opts = e.text().trim().to_string();
            {
                let mut gb = g2.borrow_mut();
                if let Some(gm) = gb.games.iter_mut().find(|x| x.exe == exe) {
                    gm.launch_options = opts.clone();
                }
                let _ = gb.save(&r);
            }
            let msg = if opts.is_empty() {
                "Options de lancement effacées.".to_string()
            } else {
                format!("Options de lancement enregistrées : {}", opts)
            };
            st.set_label(&msg);
            refresh(&l2, &g2, &r, &st, &rw, &rn);
            w.close();
        }
    });
    close_btn.connect_clicked({
        let w = win.clone();
        move |_| {
            w.close();
        }
    });
    hbar.append(&save_btn);
    hbar.append(&close_btn);
    content.append(&hbar);

    win.set_child(Some(&content));
    win.present();
}

// ============================================================================
// Fenêtre « Modifier le jeu » : titre manuel et/ou chemin de l'exécutable.
// Enregistrés dans games.json (champs name et exe). Le préfixe et le dossier
// du trainer étant dérivés du nom du fichier .exe, changer l'exe change de
// préfixe (avertissement affiché dans la fenêtre).
// ============================================================================
/// Développe un « ~ » initial (dossier personnel) dans un chemin saisi.
fn expand_user_path(s: &str) -> PathBuf {
    let s = s.trim();
    if s == "~" {
        return PathBuf::from(std::env::var("HOME").unwrap_or_default());
    }
    if let Some(rest) = s.strip_prefix("~/") {
        return PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(rest);
    }
    PathBuf::from(s)
}

// ------------------------------------------------- pré-vol au lancement --

/// Pré-vol au lancement (boutons « Lancer » et « WeMod ») : lecture du menu
/// Proton, puis (1) si le Proton a changé et qu'un préfixe existe, proposition
/// de le nettoyer (chaque version « upgrade » le préfixe sur place et peut le
/// corrompre — « Prefix has an invalid version?! ») ; (2) si le jeu est un jeu
/// Steam sans client Steam lancé, avertissement du risque de blocage avant le
/// menu principal. Puis lancement effectif (normal ou WeMod).
#[allow(clippy::too_many_arguments)]
#[allow(clippy::too_many_arguments)]
fn prelaunch(
    root: &crate::config::AppRoot,
    game0: &crate::config::Game,
    status: &Label,
    games: &Rc<RefCell<crate::config::GameList>>,
    running: &Running,
    trainer_combo: &Option<DropDown>,
    trainers: &[PathBuf],
    proton_paths: &[PathBuf],
    proton_combo: &DropDown,
    we_mod: bool,
    on_state_change: Rc<dyn Fn()>,
) {
    let sel_proton = {
        let i = proton_combo.selected();
        if i == 0 {
            None
        } else {
            proton_paths.get(i as usize - 1).cloned()
        }
    };
    let mut g = game0.clone();
    g.proton = sel_proton.map(|p| p.to_string_lossy().into_owned());
    let saved_proton = games
        .borrow()
        .games
        .iter()
        .find(|x| x.exe == g.exe)
        .and_then(|x| x.proton.clone());
    // (1) Version Proton changée + préfixe existant → proposer de le nettoyer.
    let prefix_dir = root.game_prefix(&g.exe);
    if saved_proton != g.proton
        && prefix_dir.exists()
        && !crate::prefix::game_process_running(&prefix_dir, &g.exe)
    {
        let label_of = |s: Option<&String>| -> String {
            match s {
                Some(p) => std::path::Path::new(p)
                    .file_name()
                    .map(|f| f.to_string_lossy().into_owned())
                    .unwrap_or_else(|| p.clone()),
                None => "auto (détection)".to_string(),
            }
        };
        let saved_idx = saved_proton
            .as_deref()
            .and_then(|s| proton_paths.iter().position(|p| p.to_string_lossy() == s))
            .map(|i| i as u32 + 1)
            .unwrap_or(0);
        let r = root.clone();
        let g3 = g.clone();
        let st = status.clone();
        let g2 = games.clone();
        let rn = running.clone();
        let tc = trainer_combo.clone();
        let trs = trainers.to_vec();
        let pc = proton_combo.clone();
        let pdir_arg = prefix_dir.clone();
        let on_state = on_state_change.clone();
        open_proton_clean_confirm(
            &g.name,
            &pdir_arg,
            &label_of(saved_proton.as_ref()),
            &label_of(g.proton.as_ref()),
            move || {
                let backup_note = backup_prefix_saves(&r, &g3, &prefix_dir);
                let _ = std::fs::remove_dir_all(&prefix_dir);
                if let Some(bdir) = backup_note {
                    st.set_label(&format!(
                        "Préfixe « {} » nettoyé (sauvegardes copiées dans {}) — recréation au lancement.",
                        g3.name,
                        bdir.display()
                    ));
                } else {
                    st.set_label(&format!(
                        "Préfixe « {} » nettoyé (changement de Proton) — il sera recréé au lancement.",
                        g3.name
                    ));
                }
                steam_gate_then_launch(&r, &g3, &st, &g2, &rn, &tc, &trs, we_mod, on_state.clone());
            },
            move || {
                // annulé : le menu Proton revient à la version enregistrée
                pc.set_selected(saved_idx);
            },
        );
        return;
    }
    // (2) Jeu Steam sans client lancé → avertissement, puis lancement.
    steam_gate_then_launch(
        root,
        &g,
        status,
        games,
        running,
        trainer_combo,
        trainers,
        we_mod,
        on_state_change,
    );
}

/// Variante directe de `prelaunch` utilisée par les cartes de la vue Grille.
#[allow(clippy::too_many_arguments)]
fn prelaunch_direct(
    root: &crate::config::AppRoot,
    game0: &crate::config::Game,
    sel_proton: Option<PathBuf>,
    sel_trainer: Option<PathBuf>,
    status: &Label,
    games: &Rc<RefCell<crate::config::GameList>>,
    running: &Running,
    we_mod: bool,
    on_state_change: Rc<dyn Fn()>,
) {
    let mut g = game0.clone();
    g.proton = sel_proton.map(|p| p.to_string_lossy().into_owned());
    let saved_proton = games
        .borrow()
        .games
        .iter()
        .find(|x| x.exe == g.exe)
        .and_then(|x| x.proton.clone());
    let trainers_vec: Vec<PathBuf> = sel_trainer.into_iter().collect();
    let prefix_dir = root.game_prefix(&g.exe);
    if saved_proton != g.proton
        && prefix_dir.exists()
        && !crate::prefix::game_process_running(&prefix_dir, &g.exe)
    {
        let label_of = |s: Option<&String>| -> String {
            match s {
                Some(p) => std::path::Path::new(p)
                    .file_name()
                    .map(|f| f.to_string_lossy().into_owned())
                    .unwrap_or_else(|| p.clone()),
                None => "auto (détection)".to_string(),
            }
        };
        let (r, g3, st, g2, rn, trs, pdir_arg, on_st) = (
            root.clone(),
            g.clone(),
            status.clone(),
            games.clone(),
            running.clone(),
            trainers_vec,
            prefix_dir.clone(),
            on_state_change,
        );
        open_proton_clean_confirm(
            &g.name,
            &pdir_arg,
            &label_of(saved_proton.as_ref()),
            &label_of(g.proton.as_ref()),
            move || {
                let _ = backup_prefix_saves(&r, &g3, &prefix_dir);
                let _ = std::fs::remove_dir_all(&prefix_dir);
                steam_gate_then_launch(&r, &g3, &st, &g2, &rn, &None, &trs, we_mod, on_st.clone());
            },
            move || {},
        );
        return;
    }
    steam_gate_then_launch(
        root,
        &g,
        status,
        games,
        running,
        &None,
        &trainers_vec,
        we_mod,
        on_state_change,
    );
}

/// Jeu Steam sans client Steam lancé → avertissement (risque de blocage avant
/// le menu principal) ; puis lancement effectif, en mode normal ou WeMod.
#[allow(clippy::too_many_arguments)]
fn steam_gate_then_launch(
    root: &crate::config::AppRoot,
    game: &crate::config::Game,
    status: &Label,
    games: &Rc<RefCell<crate::config::GameList>>,
    running: &Running,
    trainer_combo: &Option<DropDown>,
    trainers: &[PathBuf],
    we_mod: bool,
    on_state_change: Rc<dyn Fn()>,
) {
    if crate::prefix::is_steam_game(&game.exe) && !crate::prefix::steam_client_running() {
        let appid = crate::prefix::steam_appid(&game.exe);
        let r = root.clone();
        let g = game.clone();
        let st = status.clone();
        let g2 = games.clone();
        let rn = running.clone();
        let tc = trainer_combo.clone();
        let trs = trainers.to_vec();
        open_steam_client_confirm(game, appid, move || {
            do_launch_or_wemod(&r, &g, &st, &g2, &rn, &tc, &trs, we_mod, on_state_change.clone());
        });
    } else {
        do_launch_or_wemod(
            root,
            game,
            status,
            games,
            running,
            trainer_combo,
            trainers,
            we_mod,
            on_state_change,
        );
    }
}

/// Lancement effectif : mode normal (jeu + trainer choisi) ou WeMod.
#[allow(clippy::too_many_arguments)]
fn do_launch_or_wemod(
    root: &crate::config::AppRoot,
    game: &crate::config::Game,
    status: &Label,
    games: &Rc<RefCell<crate::config::GameList>>,
    running: &Running,
    trainer_combo: &Option<DropDown>,
    trainers: &[PathBuf],
    we_mod: bool,
    on_state_change: Rc<dyn Fn()>,
) {
    if we_mod {
        wemod_launch_game(root, game, status, games, running, on_state_change);
    } else {
        launch_game(
            root,
            game,
            status,
            games,
            running,
            trainer_combo,
            trainers,
            on_state_change,
        );
    }
}

/// Lancement effectif du jeu (+ trainer choisi) : persistance du Proton dans
/// games.json, lancement dans le préfixe dédié, suivi des processus en cours.
#[allow(clippy::too_many_arguments)]
fn launch_game(
    root: &crate::config::AppRoot,
    game: &crate::config::Game,
    status: &Label,
    games: &Rc<RefCell<crate::config::GameList>>,
    running: &Running,
    trainer_combo: &Option<DropDown>,
    trainers: &[PathBuf],
    on_state_change: Rc<dyn Fn()>,
) {
    {
        let mut gb = games.borrow_mut();
        if let Some(gm) = gb.games.iter_mut().find(|x| x.exe == game.exe) {
            gm.proton = game.proton.clone();
        }
        let _ = gb.save(root);
    }
    match crate::prefix::launch(root, game) {
        Ok(pid) => {
            let sel = trainer_combo
                .as_ref()
                .and_then(|c| trainers.get(c.selected() as usize))
                .cloned()
                .or_else(|| (trainers.len() == 1).then(|| trainers[0].clone()));
            let has_trainer = sel.is_some()
                || crate::trainer::find_latest_trainer(root, &game.exe).is_some();
            let key = game.exe.to_string_lossy().into_owned();
            running
                .borrow_mut()
                .insert(key.clone(), (pid, None, std::time::Instant::now()));
            (on_state_change)();

            if has_trainer {
                status.set_label(&format!(
                    "« {} » lancé (pid {}) — lancement du trainer dans 2,5 s…",
                    game.name, pid
                ));
                let r_c = root.clone();
                let g_c = game.clone();
                let rn_c = running.clone();
                let st_c = status.clone();
                // Décale légèrement le trainer pour laisser `proton run` initialiser
                // le préfixe (`pfx.lock`) sans course entre deux wrappers Proton.
                gtk4::glib::timeout_add_local(
                    std::time::Duration::from_millis(2500),
                    move || {
                        if rn_c.borrow().contains_key(&key) {
                            let tr = crate::trainer::spawn_trainer(&r_c, &g_c, sel.as_deref());
                            if let Some(entry) = rn_c.borrow_mut().get_mut(&key) {
                                entry.1 = tr;
                            }
                            if let Some(tpid) = tr {
                                st_c.set_label(&format!(
                                    "« {} » lancé (pid {}) — trainer actif (pid {})",
                                    g_c.name, pid, tpid
                                ));
                            }
                        }
                        gtk4::glib::ControlFlow::Break
                    },
                );
            } else {
                status.set_label(&format!("« {} » lancé (pid {})", game.name, pid));
            }
        }
        Err(e) => status.set_label(&format!("Lancement : {}", e)),
    }
}

/// WeMod + jeu dans le même préfixe : persistance du Proton choisi, fenêtre
/// « premier lancement » si le préfixe n'a jamais servi, thread
/// d'installation/lancement et suivi du canal (pattern du bouton WeMod).
fn wemod_launch_game(
    root: &crate::config::AppRoot,
    game: &crate::config::Game,
    status: &Label,
    games: &Rc<RefCell<crate::config::GameList>>,
    running: &Running,
    on_state_change: Rc<dyn Fn()>,
) {
    {
        let mut gb = games.borrow_mut();
        if let Some(gm) = gb.games.iter_mut().find(|x| x.exe == game.exe) {
            gm.proton = game.proton.clone();
        }
        let _ = gb.save(root);
    }
    // lancement en tâche de fond (WeMod démarre 3 s avant le jeu)
    // Premier lancement (préfixe à préparer : .NET 4.8, polices…) :
    // barre d'activité indéterminée pour montrer que ça travaille.
    let first_setup = crate::wemod::needs_first_setup(root, game);
    let busy = if first_setup {
        Some(BusyWin::show(
            "Lancement de WeMod",
            &format!(
                "Premier lancement de WeMod + « {} » : préparation du préfixe \
(.NET 4.8, polices, registre)… cela peut prendre plusieurs minutes.",
                game.name
            ),
        ))
    } else {
        None
    };
    let (tx, rx) = std::sync::mpsc::channel::<Result<(u32, u32), String>>();
    let r2 = root.clone();
    let g2c = game.clone();
    std::thread::spawn(move || {
        let res = crate::wemod::launch_with_game(
            &r2,
            &g2c,
            g2c.proton.as_deref().map(std::path::Path::new),
        )
        .map_err(|e| format!("{e:#}"));
        let _ = tx.send(res);
    });
    status.set_label(&format!(
        "Lancement de WeMod + « {} »… (1ʳᵉ fois : installation de .NET dans le préfixe, plusieurs minutes)",
        game.name
    ));
    let rx = Rc::new(RefCell::new(rx));
    let st2 = status.clone();
    let rn2 = running.clone();
    let key = game.exe.to_string_lossy().into_owned();
    let gname = game.name.clone();
    gtk4::glib::timeout_add_local(std::time::Duration::from_millis(250), move || {
        use std::sync::mpsc::TryRecvError;
        match rx.borrow_mut().try_recv() {
            Ok(Ok((gpid, wpid))) => {
                if let Some(b) = &busy {
                    b.close();
                }
                rn2.borrow_mut()
                    .insert(key.clone(), (gpid, Some(wpid), std::time::Instant::now()));
                st2.set_label(&format!("WeMod + « {} » lancés (pid {})", gname, gpid));
                (on_state_change)();
                gtk4::glib::ControlFlow::Break
            }
            Ok(Err(e)) => {
                if let Some(b) = &busy {
                    b.close();
                }
                st2.set_label(&format!("WeMod : {}", e));
                gtk4::glib::ControlFlow::Break
            }
            Err(TryRecvError::Empty) => gtk4::glib::ControlFlow::Continue,
            Err(_) => {
                if let Some(b) = &busy {
                    b.close();
                }
                gtk4::glib::ControlFlow::Break
            }
        }
    });
}

/// Avertissement « client Steam non lancé » : un jeu Steam (steam_appid.txt à
/// côté de l'exe ou chemin steamapps/) peut se figer AVANT le menu principal
/// sans le client Steam — l'initialisation SteamAPI attend le client (clavier
/// et manette sans effet, mais animation et musique qui continuent ; vérifié
/// sur Control Ultimate Edition). Propose de lancer quand même ou d'annuler.
fn open_steam_client_confirm(
    game: &crate::config::Game,
    appid: Option<String>,
    on_continue: impl FnOnce() + 'static,
) {
    let dlg = Window::new();
    dlg.set_title(Some("Client Steam non lancé"));
    dlg.set_default_size(560, -1);
    dlg.set_resizable(false);
    let content = GtkBox::new(Orientation::Vertical, 12);
    content.set_margin_top(16);
    content.set_margin_bottom(16);
    content.set_margin_start(16);
    content.set_margin_end(16);
    let head = Label::new(Some("⚠ Le client Steam n'est pas lancé"));
    head.add_css_class("title-3");
    head.set_xalign(0.0);
    content.append(&head);
    let appid_txt = appid
        .map(|a| format!(" (appid {})", a))
        .unwrap_or_default();
    let msg = Label::new(Some(&format!(
        "« {}{} » est un jeu Steam.\n\n\
Sans le client Steam en cours d'exécution, il peut se bloquer avant le \
menu principal : clavier et manette sans effet, mais animation et musique qui \
continuent (l'initialisation SteamAPI attend le client).\n\n\
Lance le client Steam puis relance le jeu, ou lance quand même.",
        game.name, appid_txt
    )));
    msg.set_wrap(true);
    msg.set_xalign(0.0);
    content.append(&msg);
    let hbar = GtkBox::new(Orientation::Horizontal, 6);
    hbar.set_halign(gtk4::Align::End);
    let cancel = Button::with_label("Annuler");
    cancel.connect_clicked({
        let dlg = dlg.clone();
        move |_| {
            dlg.close();
        }
    });
    let on_continue = Rc::new(RefCell::new(Some(on_continue)));
    let start_steam_btn = Button::with_label("🚀 Démarrer Steam et lancer");
    start_steam_btn.add_css_class("suggested-action");
    start_steam_btn.set_visible(crate::deps::have("steam"));
    start_steam_btn.connect_clicked({
        let dlg = dlg.clone();
        let on_cont = on_continue.clone();
        let gname = game.name.clone();
        move |_| {
            dlg.close();
            if !crate::prefix::start_steam_background() {
                if let Some(f) = on_cont.borrow_mut().take() {
                    f();
                }
                return;
            }
            let busy = BusyWin::show(
                "Démarrage du client Steam",
                &format!(
                    "Démarrage de Steam en arrière-plan avant le lancement de « {} »…",
                    gname
                ),
            );
            let ticks = Rc::new(RefCell::new(0u32));
            let ready_ticks = Rc::new(RefCell::new(0u32));
            let on_cont2 = on_cont.clone();
            gtk4::glib::timeout_add_local(std::time::Duration::from_millis(500), move || {
                let mut t = ticks.borrow_mut();
                *t += 1;
                if crate::prefix::steam_client_running() {
                    let mut rt = ready_ticks.borrow_mut();
                    *rt += 1;
                    // Laisse ~3 s à Steam après apparition du processus pour ouvrir son pipe IPC
                    if *rt >= 6 {
                        busy.close();
                        if let Some(f) = on_cont2.borrow_mut().take() {
                            f();
                        }
                        return gtk4::glib::ControlFlow::Break;
                    }
                }
                if *t >= 40 {
                    busy.close();
                    if let Some(f) = on_cont2.borrow_mut().take() {
                        f();
                    }
                    return gtk4::glib::ControlFlow::Break;
                }
                gtk4::glib::ControlFlow::Continue
            });
        }
    });

    let go = Button::with_label("Lancer quand même");
    go.connect_clicked({
        let dlg = dlg.clone();
        let on_cont = on_continue.clone();
        move |_| {
            dlg.close();
            if let Some(f) = on_cont.borrow_mut().take() {
                f();
            }
        }
    });
    hbar.append(&cancel);
    hbar.append(&go);
    hbar.append(&start_steam_btn);
    content.append(&hbar);
    dlg.set_child(Some(&content));
    dlg.present();
}

/// Sauvegarde préventive des dossiers de sauvegarde détectés ou configurés
/// dans `<root>/backups/<game_key>/` avant la suppression d'un préfixe lors
/// d'un changement de version Proton.
fn backup_prefix_saves(
    root: &crate::config::AppRoot,
    game: &crate::config::Game,
    prefix_dir: &std::path::Path,
) -> Option<PathBuf> {
    let pfx = crate::sync::effective_pfx(prefix_dir);
    let folders = if !game.save_paths.is_empty() {
        game.save_paths.clone()
    } else {
        crate::sync::detect_save_folders(&pfx)
    };
    if folders.is_empty() {
        return None;
    }
    let backup_pfx = root
        .0
        .join("backups")
        .join(root.resolve_game_key(&game.exe));
    crate::sync::sync_push(&backup_pfx, &pfx, &folders);
    if backup_pfx.exists() {
        Some(backup_pfx)
    } else {
        None
    }
}

/// Confirmation « nettoyage du préfixe » déclenchée par un changement de
/// version Proton : Proton met le préfixe à jour sur place quand on change de
/// version, ce qui peut le corrompre (« Prefix has an invalid version?! »).
/// Propose de le supprimer pour qu'il soit recréé proprement par la nouvelle
/// version — les sauvegardes qu'il contient sont alors perdues.
fn open_proton_clean_confirm(
    game_name: &str,
    prefix_dir: &std::path::Path,
    old_proton: &str,
    new_proton: &str,
    on_clean: impl FnOnce() + 'static,
    on_cancel: impl FnOnce() + 'static,
) {
    let dlg = Window::new();
    dlg.set_title(Some("Changement de version Proton"));
    dlg.set_default_size(560, -1);
    dlg.set_resizable(false);
    let content = GtkBox::new(Orientation::Vertical, 12);
    content.set_margin_top(16);
    content.set_margin_bottom(16);
    content.set_margin_start(16);
    content.set_margin_end(16);
    let head = Label::new(Some("⚠ Le préfixe doit être nettoyé"));
    head.add_css_class("title-3");
    head.set_xalign(0.0);
    content.append(&head);
    let msg = Label::new(Some(&format!(
        "Le préfixe « {} » a été utilisé avec {} et va être lancé avec {}.\n\n\
Proton met le préfixe à jour sur place quand on change de version, ce qui peut \
le corrompre (« Prefix has an invalid version?! »).\n\n\
Copy Launcher peut le supprimer pour qu'il soit recréé proprement par la \
nouvelle version — les sauvegardes qu'il contient seront alors perdues.",
        game_name, old_proton, new_proton
    )));
    msg.set_wrap(true);
    msg.set_xalign(0.0);
    content.append(&msg);
    let path_lbl = Label::new(Some(&prefix_dir.to_string_lossy()));
    path_lbl.add_css_class("dim-label");
    path_lbl.set_wrap(true);
    path_lbl.set_xalign(0.0);
    content.append(&path_lbl);
    let hbar = GtkBox::new(Orientation::Horizontal, 6);
    hbar.set_halign(gtk4::Align::End);
    let on_cancel_rc = RefCell::new(Some(on_cancel));
    let on_clean_rc = RefCell::new(Some(on_clean));
    let cancel = Button::with_label("Annuler");
    cancel.connect_clicked({
        let dlg = dlg.clone();
        move |_| {
            dlg.close();
            if let Some(f) = on_cancel_rc.borrow_mut().take() {
                f();
            }
        }
    });
    let go = Button::with_label("Nettoyer et lancer");
    go.add_css_class("destructive-action");
    go.connect_clicked({
        let dlg = dlg.clone();
        move |_| {
            dlg.close();
            if let Some(f) = on_clean_rc.borrow_mut().take() {
                f();
            }
        }
    });
    hbar.append(&cancel);
    hbar.append(&go);
    content.append(&hbar);
    dlg.set_child(Some(&content));
    dlg.present();
}

fn open_edit_game_window(
    root: &crate::config::AppRoot,
    game: &crate::config::Game,
    games: &Rc<RefCell<crate::config::GameList>>,
    list: &ListBox,
    status: &Label,
    rows: &Rows,
    running: &Running,
) {
    let win = Window::new();
    win.set_title(Some(&format!("Modifier le jeu — {}", game.name)));
    win.set_default_size(620, -1);

    let content = GtkBox::new(Orientation::Vertical, 10);
    content.set_margin_start(14);
    content.set_margin_end(14);
    content.set_margin_top(12);
    content.set_margin_bottom(12);

    let head = Label::new(Some(&format!(
        "Modifier le titre et/ou l'exécutable de « {} » :",
        game.name
    )));
    head.set_wrap(true);
    head.set_xalign(0.0);
    content.append(&head);

    let name_lbl = Label::new(Some("Titre du jeu"));
    name_lbl.set_xalign(0.0);
    let name_entry = Entry::new();
    name_entry.set_text(&game.name);
    name_entry.set_hexpand(true);
    name_entry.set_placeholder_text(Some("Nom affiché du jeu"));
    name_entry.set_tooltip_text(Some("Nom affiché dans la liste des jeux"));
    content.append(&name_lbl);
    content.append(&name_entry);

    let exe_lbl = Label::new(Some("Chemin de l'exécutable (.exe)"));
    exe_lbl.set_xalign(0.0);
    let exe_row = GtkBox::new(Orientation::Horizontal, 8);
    let exe_entry = Entry::new();
    exe_entry.set_text(&game.exe.display().to_string());
    exe_entry.set_hexpand(true);
    exe_entry.set_placeholder_text(Some("/chemin/vers/jeu.exe"));
    exe_entry.set_tooltip_text(Some("Chemin complet du fichier .exe du jeu (~ accepté)"));
    let browse_btn = Button::with_label("Parcourir…");
    exe_row.append(&exe_entry);
    exe_row.append(&browse_btn);
    content.append(&exe_lbl);
    content.append(&exe_row);

    browse_btn.connect_clicked({
        let e2 = exe_entry.clone();
        move |_| {
            let e3 = e2.clone();
            let fdlg = FileDialog::new();
            fdlg.set_title("Sélectionner le fichier du jeu (.exe)");
            fdlg.set_default_filter(exe_filter().as_ref());
            fdlg.open(
                Option::<&gtk4::Window>::None,
                Option::<&gtk4::gio::Cancellable>::None,
                move |res| {
                    if let Ok(file) = res {
                        if let Some(p) = file.path() {
                            e3.set_text(&p.display().to_string());
                        }
                    }
                },
            );
        }
    });

    let info = Label::new(Some(
        "Le préfixe Proton/Wine et le dossier du trainer sont dérivés du nom du \
fichier .exe : changer d'exécutable renomme automatiquement ces dossiers pour \
conserver les données du jeu (sauvegardes, trainers).",
    ));
    info.set_wrap(true);
    info.set_xalign(0.0);
    info.add_css_class("dim-label");
    content.append(&info);

    let result = Label::default();
    result.set_wrap(true);
    result.set_xalign(0.0);
    result.set_hexpand(true);
    content.append(&result);

    let hbar = GtkBox::new(Orientation::Horizontal, 8);
    let save_btn = Button::with_label("💾 Enregistrer");
    save_btn.add_css_class("suggested-action");
    let close_btn = Button::with_label("Fermer");
    hbar.append(&save_btn);
    hbar.append(&close_btn);
    content.append(&hbar);

    save_btn.connect_clicked({
        let ne = name_entry.clone();
        let ee = exe_entry.clone();
        let g2 = games.clone();
        let old_exe = game.exe.clone();
        let r = root.clone();
        let st = status.clone();
        let l2 = list.clone();
        let rw = rows.clone();
        let rn = running.clone();
        let res = result.clone();
        let w = win.clone();
        move |_| {
            let new_name = ne.text().trim().to_string();
            if new_name.is_empty() {
                res.set_label("Le titre ne peut pas être vide.");
                return;
            }
            let typed = ee.text();
            if typed.trim().is_empty() {
                res.set_label("Le chemin de l'exécutable ne peut pas être vide.");
                return;
            }
            let new_exe = expand_user_path(&typed);
            let ext_ok = new_exe
                .extension()
                .map(|e| e.to_string_lossy().to_lowercase())
                .as_deref()
                == Some("exe");
            if !ext_ok {
                res.set_label("Le chemin doit pointer vers un fichier .exe.");
                return;
            }
            if !new_exe.is_file() {
                res.set_label(&format!("Fichier introuvable : {}", new_exe.display()));
                return;
            }
            let new_exe = new_exe.canonicalize().unwrap_or(new_exe);
            let mut msg;
            {
                let mut gb = g2.borrow_mut();
                let Some(pos) = gb.games.iter().position(|x| x.exe == old_exe) else {
                    res.set_label("Ce jeu n'est plus dans la liste.");
                    return;
                };
                if new_exe != old_exe {
                    if let Some(other) = gb
                        .games
                        .iter()
                        .enumerate()
                        .find(|(i, x)| *i != pos && x.exe == new_exe)
                        .map(|(_, x)| x)
                    {
                        res.set_label(&format!(
                            "Un autre jeu utilise déjà ce chemin (« {} »).",
                            other.name
                        ));
                        return;
                    }
                }
                let old_name = gb.games[pos].name.clone();
                gb.games[pos].name = new_name.clone();
                gb.games[pos].exe = new_exe.clone();
                if let Err(e) = gb.save(&r) {
                    gb.games[pos].name = old_name;
                    gb.games[pos].exe = old_exe.clone();
                    res.set_label(&format!("Erreur d'enregistrement : {e}"));
                    return;
                }
                msg = format!("Jeu modifié : « {} » — {}", new_name, new_exe.display());
                // Exécutable changé → renommer les dossiers préfixe/trainers/log
                // pour conserver les données (sauvegardes, trainers) du jeu.
                if new_exe != old_exe {
                    for m in r.rename_game_data(&old_exe, &new_exe) {
                        msg.push_str(&format!(" — {}", m));
                    }
                }
            }
            st.set_label(&msg);
            refresh(&l2, &g2, &r, &st, &rw, &rn);
            w.close();
        }
    });

    close_btn.connect_clicked({
        let w = win.clone();
        move |_| {
            w.close();
        }
    });

    win.set_child(Some(&content));
    win.present();
}

// ============================================================================
// Fenêtre « Rechercher un jeu » : jeux trouvés dans Steam / Heroic / Faugus,
// avec champ de filtre en direct (nom, source ou chemin) et un bouton
// d'ajout derrière chaque jeu trouvé.
// ============================================================================
#[derive(Clone)]
struct GameSearchCtx {
    root: crate::config::AppRoot,
    games: Rc<RefCell<crate::config::GameList>>,
    list: ListBox,
    status: Label,
    rows: Rows,
    running: Running,
}

fn open_search_window(
    parent: &ApplicationWindow,
    root: &crate::config::AppRoot,
    games: &Rc<RefCell<crate::config::GameList>>,
    list: &ListBox,
    status: &Label,
    rows: &Rows,
    running: &Running,
) {
    let found = crate::library::scan_all();
    let native_linux = crate::library::scan_steam_linux_native();
    let win = Window::new();
    win.set_title(Some(&format!("Rechercher un jeu — {} trouvés", found.len())));
    win.set_default_size(820, 520);
    win.set_transient_for(Some(parent));

    let content = GtkBox::new(Orientation::Vertical, 10);
    content.set_margin_start(14);
    content.set_margin_end(14);
    content.set_margin_top(12);
    content.set_margin_bottom(12);

    let head = Label::new(Some(
        "Jeux installés via Steam, Heroic, Lutris, Bottles ou Faugus :",
    ));
    head.set_halign(gtk4::Align::Start);
    head.set_wrap(true);

    // champ de filtre en direct : nom, source ou chemin
    let entry = Entry::new();
    entry.set_placeholder_text(Some(
        "Rechercher : nom du jeu, source (Steam/Heroic/Lutris/Bottles/Faugus) ou chemin…",
    ));
    entry.set_hexpand(true);
    entry.set_tooltip_text(Some("Filtre la liste à chaque frappe"));

    let info = Label::new(Some(""));
    info.set_halign(gtk4::Align::Start);
    info.set_wrap(true);

    let scroll = ScrolledWindow::default();
    scroll.set_vexpand(true);
    let lbox = ListBox::default();
    scroll.set_child(Some(&lbox));

    let close_btn = Button::with_label("Fermer");
    close_btn.connect_clicked({
        let w = win.clone();
        move |_| { w.close(); }
    });
    let hbar = GtkBox::new(Orientation::Horizontal, 8);
    hbar.append(&close_btn);

    content.append(&head);
    content.append(&entry);
    content.append(&info);
    content.append(&scroll);
    content.append(&hbar);

    let all = Rc::new(found);
    let native = Rc::new(native_linux);
    let ctx = GameSearchCtx {
        root: root.clone(),
        games: games.clone(),
        list: list.clone(),
        status: status.clone(),
        rows: rows.clone(),
        running: running.clone(),
    };
    let rows_tracker: Rc<RefCell<Vec<GtkBox>>> = Rc::new(RefCell::new(Vec::new()));

    // reconstruction à chaque frappe (filtre en direct)
    entry.connect_changed({
        let all2 = all.clone();
        let nat2 = native.clone();
        let ctx2 = ctx.clone();
        let info2 = info.clone();
        let lbox2 = lbox.clone();
        let rt2 = rows_tracker.clone();
        move |e: &Entry| {
            let q = e.text().to_string();
            rebuild_found_list(&all2, &nat2, &q, &ctx2, &info2, &lbox2, &rt2);
        }
    });

    // affichage initial : tous les jeux trouvés
    rebuild_found_list(&all, &native, "", &ctx, &info, &lbox, &rows_tracker);

    win.set_child(Some(&content));
    win.present();
}

/// (Re)construit la liste des jeux trouvés filtrée par `q` (nom, source ou
/// chemin — insensible à la casse). Vide la liste précédente via le tracker
/// de lignes (retrait par `parent()`, wrapper ListBoxRow).
fn rebuild_found_list(
    all: &[crate::library::FoundGame],
    native_linux: &[crate::library::NativeLinuxSteamGame],
    q: &str,
    ctx: &GameSearchCtx,
    info: &Label,
    lbox: &ListBox,
    rows: &Rc<RefCell<Vec<GtkBox>>>,
) {
    {
        let mut pr = rows.borrow_mut();
        for r in pr.drain(..) {
            match r.parent() {
                Some(p) => lbox.remove(&p),
                None => lbox.remove(&r),
            }
        }
    }
    let ql = q.trim().to_lowercase();
    let matches: Vec<&crate::library::FoundGame> = all.iter().filter(|g| {
        ql.is_empty()
            || g.name.to_lowercase().contains(&ql)
            || g.source.to_lowercase().contains(&ql)
            || g.exe.to_string_lossy().to_lowercase().contains(&ql)
    }).collect();
    let native_matches: Vec<&crate::library::NativeLinuxSteamGame> = native_linux
        .iter()
        .filter(|g| {
            ql.is_empty()
                || g.name.to_lowercase().contains(&ql)
                || "steam".contains(&ql)
                || g.dir.to_string_lossy().to_lowercase().contains(&ql)
        })
        .collect();

    if matches.is_empty() && native_matches.is_empty() {
        if ql.is_empty() {
            info.set_label("Aucun jeu trouvé (Steam, Heroic ou Faugus non installés, ou aucun jeu détecté).");
        } else {
            info.set_label(&format!("Aucun jeu ne correspond à « {} ».", q.trim()));
        }
        return;
    }
    info.set_label(&format!(
        "{} jeu(x) Windows (.exe) détecté(s){} — clique sur « + Ajouter » :",
        matches.len(),
        if native_matches.is_empty() {
            String::new()
        } else {
            format!(" (+ {} en version Linux native)", native_matches.len())
        }
    ));

    for fg in matches {
        let row = GtkBox::new(Orientation::Horizontal, 10);
        row.set_margin_top(6);
        row.set_margin_bottom(6);
        let src = Label::new(Some(fg.source));
        src.add_css_class("dim-label");
        src.set_width_chars(7);
        src.set_xalign(0.0);
        let vb = GtkBox::new(Orientation::Vertical, 2);
        vb.set_hexpand(true);
        let nm = Label::new(Some(&fg.name));
        nm.set_hexpand(true);
        nm.set_xalign(0.0);
        nm.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        nm.set_tooltip_text(Some(&fg.name));
        let ex = Label::new(Some(&fg.exe.display().to_string()));
        ex.add_css_class("dim-label");
        ex.set_hexpand(true);
        ex.set_xalign(0.0);
        ex.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        ex.set_tooltip_text(Some(&fg.exe.display().to_string()));
        vb.append(&nm);
        vb.append(&ex);

        let already = ctx
            .games
            .borrow()
            .games
            .iter()
            .any(|g| crate::library::same_exe_path(&g.exe, &fg.exe));
        let add_btn = Button::default();
        let abl = Label::new(Some(if already { "✓ Déjà dans la liste" } else { "+ Ajouter" }));
        add_btn.set_child(Some(&abl));
        add_btn.set_sensitive(!already);
        let add_c = add_btn.clone();
        add_btn.connect_clicked({
            let fg = fg.clone();
            let g2 = ctx.games.clone();
            let r = ctx.root.clone();
            let st = ctx.status.clone();
            let l2 = ctx.list.clone();
            let rw = ctx.rows.clone();
            let rn = ctx.running.clone();
            move |_| {
                let exe_key = r.resolve_game_key(&fg.exe);
                {
                    let mut gb = g2.borrow_mut();
                    if gb
                        .games
                        .iter()
                        .any(|g| crate::library::same_exe_path(&g.exe, &fg.exe))
                    {
                        st.set_label(&format!("« {} » est déjà dans la liste.", fg.name));
                        return;
                    }
                    gb.games.push(crate::config::Game::with_name(fg.name.clone(), fg.exe.clone()));
                    if let Err(e) = gb.save(&r) {
                        st.set_label(&format!("Erreur d'enregistrement : {}", e));
                        return;
                    }
                }
                add_c.set_sensitive(false);
                st.set_label(&format!("« {} » ajouté — téléchargement du trainer FLiNG en arrière-plan…", fg.name));
                refresh(&l2, &g2, &r, &st, &rw, &rn);
                {
                    let added_game =
                        crate::config::Game::with_name(fg.name.clone(), fg.exe.clone());
                    let (l_c, g_c, r_c, st_c, rw_c, rn_c) = (
                        l2.clone(),
                        g2.clone(),
                        r.clone(),
                        st.clone(),
                        rw.clone(),
                        rn.clone(),
                    );
                    crate::ui_metadata::ensure_game_metadata_async(
                        r.clone(),
                        added_game,
                        move |res| {
                            if res.is_ok() {
                                refresh(&l_c, &g_c, &r_c, &st_c, &rw_c, &rn_c);
                            }
                        },
                    );
                }
                spawn_trainer_download(
                    r.clone(),
                    exe_key,
                    fg.name.clone(),
                    l2.clone(),
                    g2.clone(),
                    st.clone(),
                    rw.clone(),
                    rn.clone(),
                    None,
                );
            }
        });
        row.append(&src);
        row.append(&vb);
        row.append(&add_btn);
        rows.borrow_mut().push(row.clone());
        lbox.append(&row);
    }

    for ng in native_matches {
        let row = GtkBox::new(Orientation::Horizontal, 10);
        row.set_margin_top(6);
        row.set_margin_bottom(6);
        let src = Label::new(Some("Steam"));
        src.add_css_class("dim-label");
        src.set_width_chars(7);
        src.set_xalign(0.0);
        let vb = GtkBox::new(Orientation::Vertical, 2);
        vb.set_hexpand(true);
        let nm = Label::new(Some(&ng.name));
        nm.set_hexpand(true);
        nm.set_xalign(0.0);
        nm.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        let hint = Label::new(Some(
            "Version Linux native (sans .exe) — activer Proton dans Steam (Propriétés → Compatibilité) pour télécharger le .exe Windows",
        ));
        hint.add_css_class("dim-label");
        hint.set_hexpand(true);
        hint.set_xalign(0.0);
        hint.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        hint.set_tooltip_text(Some(&format!(
            "{}\nCopy Launcher et les trainers FLiNG/WeMod nécessitent la version Windows (.exe) du jeu.\nDans Steam : clic droit sur « {} » → Propriétés → Compatibilité → cocher « Forcer l'utilisation d'un outil de compatibilité Steam Play ».",
            ng.dir.display(),
            ng.name
        )));
        vb.append(&nm);
        vb.append(&hint);

        let badge = Button::with_label("Linux natif");
        badge.set_sensitive(false);
        badge.set_valign(gtk4::Align::Center);
        row.append(&src);
        row.append(&vb);
        row.append(&badge);
        rows.borrow_mut().push(row.clone());
        lbox.append(&row);
    }
}

// ============================================================================
// Module de recherche de trainer « le bon » : fenêtre FLiNG avec champ de
// requête (affiné si le mauvais trainer a été téléchargé), chaque article
// avec un bouton de téléchargement. La recherche tourne dans un thread
// d'arrière-plan (fenêtre responsive), les résultats arrivent par canal.
// ============================================================================
fn open_trainer_search_window(
    root: &crate::config::AppRoot,
    game: &crate::config::Game,
    games: &Rc<RefCell<crate::config::GameList>>,
    list: &ListBox,
    status: &Label,
    rows: &Rows,
    running: &Running,
) {
    let exe_stem = root.resolve_game_key(&game.exe);
    let win = Window::new();
    win.set_title(Some(&format!("Trainers FLiNG — {}", game.name)));
    win.set_default_size(760, 520);

    let content = GtkBox::new(Orientation::Vertical, 10);
    content.set_margin_start(14);
    content.set_margin_end(14);
    content.set_margin_top(12);
    content.set_margin_bottom(12);

    let head = Label::new(Some("Recherche d'un trainer FLiNG — affine la requête si le mauvais a été téléchargé :"));
    head.set_halign(gtk4::Align::Start);
    head.set_wrap(true);

    // champ de requête + bouton Rechercher
    let qbar = GtkBox::new(Orientation::Horizontal, 8);
    let entry = Entry::new();
    entry.set_hexpand(true);
    entry.set_text(&game.name);
    entry.set_tooltip_text(Some("Nom du jeu à chercher sur FLiNG (Entrée pour lancer la recherche)"));
    let go_btn = Button::with_label("🔍 Rechercher");
    qbar.append(&entry);
    qbar.append(&go_btn);

    let info = Label::new(Some(""));
    info.set_halign(gtk4::Align::Start);
    info.set_wrap(true);

    let scroll = ScrolledWindow::default();
    scroll.set_vexpand(true);
    let lbox = ListBox::default();
    scroll.set_child(Some(&lbox));

    let close_btn = Button::with_label("Fermer");
    close_btn.connect_clicked({
        let w = win.clone();
        move |_| { w.close(); }
    });
    let hbar = GtkBox::new(Orientation::Horizontal, 8);
    hbar.append(&close_btn);

    content.append(&head);
    content.append(&qbar);
    content.append(&info);
    content.append(&scroll);
    content.append(&hbar);
    win.set_child(Some(&content));
    win.present();
    let picker_rows: Rc<RefCell<Vec<GtkBox>>> = Rc::new(RefCell::new(Vec::new()));
    let ctx = SearchCtx {
        root: root.clone(),
        games: games.clone(),
        list: list.clone(),
        status: status.clone(),
        rows: rows.clone(),
        running: running.clone(),
        exe_stem,
    };

    go_btn.connect_clicked({
        let ctx2 = ctx.clone();
        let info2 = info.clone();
        let lbox2 = lbox.clone();
        let pr2 = picker_rows.clone();
        let e = entry.clone();
        move |_| {
            let q = e.text().trim().to_string();
            if !q.is_empty() {
                run_trainer_search(&ctx2, &q, &info2, &lbox2, &pr2);
            }
        }
    });
    // Entrée dans le champ : relance la recherche
    entry.connect_activate({
        let ctx2 = ctx.clone();
        let info2 = info.clone();
        let lbox2 = lbox.clone();
        let pr2 = picker_rows.clone();
        let e = entry.clone();
        move |_| {
            let q = e.text().trim().to_string();
            if !q.is_empty() {
                run_trainer_search(&ctx2, &q, &info2, &lbox2, &pr2);
            }
        }
    });

    // recherche initiale sur le nom du jeu
    run_trainer_search(&ctx, &game.name, &info, &lbox, &picker_rows);
}

// ---------------------------------------------------------------------------
// Contexte partagé du module de recherche trainer (clones propriétaires).
// ---------------------------------------------------------------------------
#[derive(Clone)]
struct SearchCtx {
    root: crate::config::AppRoot,
    games: Rc<RefCell<crate::config::GameList>>,
    list: ListBox,
    status: Label,
    rows: Rows,
    running: Running,
    exe_stem: String,
}

/// Lance une recherche FLiNG pour `query` : vide la liste des articles,
/// cherche dans un thread ouvrier, charge les résultats par timer glib.
fn run_trainer_search(
    ctx: &SearchCtx,
    query: &str,
    info: &Label,
    lbox: &ListBox,
    picker_rows: &Rc<RefCell<Vec<GtkBox>>>,
) {
    let ctx = ctx.clone();
    let info = info.clone();
    let lbox = lbox.clone();
    let picker_rows = picker_rows.clone();
    {
        let mut pr = picker_rows.borrow_mut();
        for r in pr.drain(..) {
            match r.parent() {
                Some(p) => lbox.remove(&p),
                None => lbox.remove(&r),
            }
        }
    }
    info.set_label("Recherche en cours sur FLiNG…");
    let qmsg = query.to_string();
    let qthread = query.to_string();
    let (tx, rx) = std::sync::mpsc::channel::<Vec<String>>();
    std::thread::spawn(move || {
        let pages = crate::trainer::find_pages(&qthread);
        let _ = tx.send(pages);
    });
    let rx = Rc::new(RefCell::new(rx));
    gtk4::glib::timeout_add_local(std::time::Duration::from_millis(250), move || {
        use std::sync::mpsc::TryRecvError;
        match rx.borrow_mut().try_recv() {
            Ok(pages) => {
                if pages.is_empty() {
                    info.set_label(&format!(
                        "Aucun article FLiNG pour « {} » — essaie une requête plus courte.", qmsg));
                } else {
                    info.set_label(&format!(
                        "{} articles trouvés — clique sur « Télécharger » sur le bon :", pages.len()));
                    for page in pages {
                        let row = GtkBox::new(Orientation::Horizontal, 10);
                        row.set_margin_top(6);
                        row.set_margin_bottom(6);
                        let vb = GtkBox::new(Orientation::Vertical, 2);
                        vb.set_hexpand(true);
                        let pt = crate::trainer::page_title(&page);
                        let t = Label::new(Some(&pt));
                        t.set_hexpand(true);
                        t.set_xalign(0.0);
                        t.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                        t.set_tooltip_text(Some(&pt));
                        let ul = Label::new(Some(&page));
                        ul.add_css_class("dim-label");
                        ul.set_hexpand(true);
                        ul.set_xalign(0.0);
                        ul.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                        ul.set_tooltip_text(Some(&page));
                        vb.append(&t);
                        vb.append(&ul);
                        let dl_btn = Button::with_label("⬇ Télécharger");
                        let dl_c = dl_btn.clone();
                        dl_btn.connect_clicked({
                            let page = page.clone();
                            let r = ctx.root.clone();
                            let key = ctx.exe_stem.clone();
                            let st2 = ctx.status.clone();
                            let l2 = ctx.list.clone();
                            let g2 = ctx.games.clone();
                            let rw2 = ctx.rows.clone();
                            let rn2 = ctx.running.clone();
                            let btn = dl_c;
                            move |_| {
                                btn.set_sensitive(false);
                                btn.set_label("⏳ Téléchargement…");
                                st2.set_label(&format!(
                                    "Téléchargement : {}",
                                    crate::trainer::page_title(&page)
                                ));
                                let (tx, rx) =
                                    std::sync::mpsc::channel::<Result<PathBuf, String>>();
                                let r_thread = r.clone();
                                let k_thread = key.clone();
                                let p_thread = page.clone();
                                std::thread::spawn(move || {
                                    let res = crate::trainer::fetch_trainer_from_page(
                                        &r_thread, &k_thread, &p_thread,
                                    )
                                    .map_err(|e| format!("{e:#}"));
                                    let _ = tx.send(res);
                                });
                                let rx = Rc::new(RefCell::new(rx));
                                let btn2 = btn.clone();
                                let st3 = st2.clone();
                                let l3 = l2.clone();
                                let g3 = g2.clone();
                                let rw3 = rw2.clone();
                                let rn3 = rn2.clone();
                                let r3 = r.clone();
                                gtk4::glib::timeout_add_local(
                                    std::time::Duration::from_millis(250),
                                    move || {
                                        use std::sync::mpsc::TryRecvError;
                                        match rx.borrow_mut().try_recv() {
                                            Ok(Ok(p)) => {
                                                st3.set_label(&format!(
                                                    "Trainer installé : {}",
                                                    p.display()
                                                ));
                                                btn2.set_label("✓ Installé");
                                                refresh(&l3, &g3, &r3, &st3, &rw3, &rn3);
                                                gtk4::glib::ControlFlow::Break
                                            }
                                            Ok(Err(e)) => {
                                                st3.set_label(&format!(
                                                    "Échec du téléchargement : {}",
                                                    e
                                                ));
                                                btn2.set_label("⬇ Télécharger");
                                                btn2.set_sensitive(true);
                                                gtk4::glib::ControlFlow::Break
                                            }
                                            Err(TryRecvError::Empty) => {
                                                gtk4::glib::ControlFlow::Continue
                                            }
                                            Err(_) => {
                                                btn2.set_label("⬇ Télécharger");
                                                btn2.set_sensitive(true);
                                                gtk4::glib::ControlFlow::Break
                                            }
                                        }
                                    },
                                );
                            }
                        });
                        row.append(&vb);
                        row.append(&dl_btn);
                        picker_rows.borrow_mut().push(row.clone());
                        lbox.append(&row);
                    }
                }
                gtk4::glib::ControlFlow::Break
            }
            Err(TryRecvError::Empty) => gtk4::glib::ControlFlow::Continue,
            Err(_) => gtk4::glib::ControlFlow::Break,
        }
    });
}
