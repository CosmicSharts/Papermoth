//! Signatures with certificates: the IDs of the user, asking what goes into a signature, and telling in plain words what
//! the signatures in a document are worth.

use crate::app::App;
use crate::command::{Cmd, Panel, Tool};
use crate::dialogs::{self, Choose, Dialog, Password, Say, buttons, problem};
use crate::files::{plain_error, stem};
use crate::kit;
use crate::platform::{self, Ask, Picked};
use crate::popup::when;
use egui::{Rect, RichText, ScrollArea, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use papermoth_core::cert::{Bearer, Cert, Key, P12Error, Person, Trust, own_cert};
use papermoth_core::create::base64 as unpack;
use papermoth_core::export::base64 as pack;
use papermoth_core::render::Paint;
use papermoth_core::sign::{self, Face, Place, Purpose, Signature, State, Wish};
use papermoth_core::{Doc, Id};
use serde::{Deserialize, Serialize};
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};

const KEYS: (&str, &[&str]) = ("Digital IDs", &["p12", "pfx"]);
const CARDS: (&str, &[&str]) = ("Certificates", &["cer", "crt", "pem", "der", "p7b", "p7c"]);

// ---- The IDs of the user -----------------------------------------------------------------

/// An ID as it is kept with the settings: the key stays locked in its file.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    p12: String,
    cert: String,
    /// It has no password.
    open: bool,
}

pub struct MyId {
    kept: Kept,
    cert: Cert,
}

static IDS: Mutex<Option<Arc<Vec<MyId>>>> = Mutex::new(None);

fn read_ids() -> Vec<MyId> {
    let b = platform::read_setting("ids.json").unwrap_or_default();
    let v: Vec<Kept> = serde_json::from_slice(&b).unwrap_or_default();
    v.into_iter().filter_map(|kept| Some(MyId { cert: Cert::read(&unpack(&kept.cert)?)?, kept })).collect()
}
fn ids() -> Arc<Vec<MyId>> {
    IDS.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(|| Arc::new(read_ids())).clone()
}
fn change_ids(f: impl FnOnce(&mut Vec<MyId>)) {
    // Another window may have changed the list meanwhile.
    let mut v = read_ids();
    f(&mut v);
    let b = serde_json::to_vec(&v.iter().map(|i| &i.kept).collect::<Vec<_>>()).unwrap_or_default();
    platform::write_setting("ids.json", &b);
    *IDS.lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(v));
}
fn add_id(b: &Bearer, pw: &str) {
    let kept = Kept { p12: pack(&b.write_p12(pw)), cert: pack(&b.cert.der), open: pw.is_empty() };
    let cert = b.cert.clone();
    change_ids(|v| {
        // The same one again takes the place of the old one.
        v.retain(|i| i.cert != cert);
        v.push(MyId { kept, cert });
    });
}

impl MyId {
    fn title(&self) -> String {
        let by = if self.cert.is_own() { "made here".to_string() } else { self.cert.issuer_name() };
        format!("{}  ·  {by}", self.cert.name())
    }
    fn over(&self) -> bool {
        self.cert.to < papermoth_core::unix_time()
    }
    fn open(&self, pw: &str) -> Result<Bearer, P12Error> {
        Bearer::read_p12(&unpack(&self.kept.p12).ok_or(P12Error::Bad)?, pw)
    }
}

// ---- Who is trusted ----------------------------------------------------------------------

/// The certificates the user trusts.
fn trusted() -> Vec<Cert> {
    let b = platform::read_setting("trusted.json").unwrap_or_default();
    let v: Vec<String> = serde_json::from_slice(&b).unwrap_or_default();
    v.iter().filter_map(|c| Cert::read(&unpack(c)?)).collect()
}
/// Goes up whenever the list of trusted people changes.
static CHANGES: AtomicU64 = AtomicU64::new(0);
fn change_trusted(f: impl FnOnce(&mut Vec<Cert>)) {
    CHANGES.fetch_add(1, Relaxed);
    let mut v = trusted();
    f(&mut v);
    let b = serde_json::to_vec(&v.iter().map(|c| pack(&c.der)).collect::<Vec<_>>()).unwrap_or_default();
    platform::write_setting("trusted.json", &b);
}

/// The certificates this computer trusts.
fn known() -> &'static [Cert] {
    static ROOTS: OnceLock<Vec<Cert>> = OnceLock::new();
    ROOTS.get_or_init(|| {
        #[cfg(not(target_arch = "wasm32"))]
        let v = rustls_native_certs::load_native_certs().certs.iter().filter_map(|c| Cert::read(c.as_ref())).collect();
        #[cfg(target_arch = "wasm32")]
        let v = vec![];
        v
    })
}

// ---- Checking ----------------------------------------------------------------------------

/// What is known about the signatures of a document.
#[derive(Default)]
pub struct Checked {
    asked: u64,
    /// The state of the document that the list belongs to.
    pub rev: u64,
    pub list: Arc<Vec<Signature>>,
    seen: (u64, f64),
}

/// Check the signatures of the document in front when it is new or has changed.
pub fn watch(app: &mut App) {
    let now = app.s.ctx.input(|i| i.time);
    let Some(t) = app.tabs.get_mut(app.now) else { return };
    let rev = t.doc.rev();
    if t.signs.asked == rev {
        return;
    }
    if !t.doc.is_signed() {
        t.signs = Checked { asked: rev, rev, ..Default::default() };
        return;
    }
    if t.signs.asked != 0 && t.is_dirty() {
        // Work in progress is only looked at while someone watches, and after a pause.
        if t.panel != Some(Panel::Signatures) {
            return;
        }
        if t.signs.seen.0 != rev {
            t.signs.seen = (rev, now);
        }
        let wait = 0.8 - (now - t.signs.seen.1);
        if wait > 0. {
            app.s.ctx.request_repaint_after(std::time::Duration::from_secs_f64(wait));
            return;
        }
    }
    t.signs.asked = rev;
    let (id, doc, pw, mine) = (t.id, t.doc.clone(), t.password.clone(), trusted());
    let send = app.s.service.sender();
    platform::spawn(move || {
        let v = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| sign::check(&doc, &pw, known(), &mine))).unwrap_or_default();
        send(Box::new(move |app: &mut App| {
            if let Some(t) = app.tabs.iter_mut().find(|t| t.id == id) {
                t.signs.rev = rev;
                t.signs.list = Arc::new(v);
            }
        }));
    });
}

/// Look at all open documents again, as when someone is trusted now.
fn again(app: &mut App) {
    for t in &mut app.tabs {
        t.signs.asked = 0;
    }
}

/// What there is to say about a signature: the sign in front, the main words, and the rest.
pub fn verdict(g: &Signature) -> (&'static str, String, Vec<String>) {
    let who = if g.who.trim().is_empty() { "someone unnamed" } else { g.who.trim() };
    let head = match g.purpose {
        Purpose::Sign => format!("Signed by {who}"),
        Purpose::Certify => format!("Certified by {who}"),
        Purpose::Time => format!("Time confirmed by {who}"),
    };
    let mut v = vec![];
    match &g.state {
        State::Good if g.later.none() => v.push("Not changed since.".to_string()),
        State::Good if g.later.allowed(g.level) => v.push(format!("The pages are as they were signed. Since then: {}.", g.later.words())),
        State::Good => v.push(format!("Changed after signing: {}.", g.later.words())),
        State::Changed => v.push("Not valid: the signed part of the file has been changed.".into()),
        State::Broken(w) => v.push(format!("This signature cannot be checked. {w}")),
    }
    if g.chain.is_empty() {
        // Without a certificate there is nobody to know.
    } else {
        let top = g.chain.last().map(|c| if c.is_own() { c.name() } else { c.issuer_name() }).unwrap_or_default();
        v.push(match g.trust {
            Trust::Known if g.chain.len() == 1 => "You trust this signer.".into(),
            Trust::Known => format!("Who they are is confirmed by {top}."),
            Trust::Own => "They made this ID themselves, so nobody confirms who they are.".into(),
            Trust::Unknown => format!("{top} confirms who they are, but this computer does not know {top}."),
        });
        if g.expired {
            v.push("Their certificate was not valid at that time.".into());
        }
    }
    match (&g.stamped, g.said) {
        (Some((t, by, _)), _) => v.push(format!("{}, confirmed by the time server {by}.", when(Some(*t)))),
        (None, Some(t)) => v.push(format!("{}, by the clock of their computer.", when(Some(t)))),
        _ => {}
    }
    for (l, t) in [("Reason", &g.reason), ("Location", &g.location), ("Contact", &g.contact)] {
        if !t.trim().is_empty() {
            v.push(format!("{l}: {}", t.trim()));
        }
    }
    if g.purpose == Purpose::Certify {
        v.push(LEVELS[g.level.unwrap_or(2).clamp(1, 3) as usize - 1].1.into());
    }
    (if g.bad() { "cross" } else if g.fine() { "ok" } else { "warn" }, head, v)
}

/// All signatures of a document in one line.
pub fn summary(v: &[Signature], dirty: bool) -> (&'static str, String) {
    let real: Vec<&Signature> = v.iter().filter(|g| g.purpose != Purpose::Time).collect();
    let real = if real.is_empty() { v.iter().collect() } else { real };
    let (icon, mut t) = if real.iter().any(|g| matches!(g.state, State::Changed | State::Broken(_))) {
        ("cross", if real.len() == 1 { "The signature on this document is not valid." } else { "At least one signature on this document is not valid." }.to_string())
    } else if real.iter().any(|g| g.bad()) {
        ("cross", "This document was changed after it was signed.".into())
    } else if let Some(c) = real.iter().find(|g| g.purpose == Purpose::Certify) {
        (if c.fine() { "certificate" } else { "warn" }, format!("Certified by {}{}.", c.who, if c.fine() { ", and valid" } else { ". Who that is, is not confirmed" }))
    } else if real.iter().all(|g| g.fine()) {
        ("certificate", if real.len() == 1 { "Signed, and the signature is valid." } else { "Signed, and all signatures are valid." }.into())
    } else {
        ("warn", "Signed and not changed since, but it is not confirmed who signed it.".into())
    };
    if dirty {
        t += " Your changes are not saved yet.";
    }
    (icon, t)
}

// ---- The panel ---------------------------------------------------------------------------

enum Do {
    Go(usize),
    Details(usize),
    Trust(usize),
    Sign(Id),
}

pub fn panel(ui: &mut Ui, app: &mut App) {
    let crate::app::App { tabs, now, s, .. } = app;
    let t = &mut tabs[*now];
    let list = t.signs.list.clone();
    let (form, places) = (t.form(), t.places());
    let open: Vec<(String, Id, usize)> = form
        .fields
        .iter()
        .filter(|f| f.kind == papermoth_core::forms::FieldKind::Sign && f.value.is_empty())
        .filter_map(|f| {
            let w = f.widgets.iter().find(|w| !w.hidden && w.rect.area() > 0.)?;
            Some((f.name.clone(), w.id, *places.get(&w.page)?))
        })
        .collect();
    if list.is_empty() && open.is_empty() {
        let text = if t.signs.rev != t.doc.rev() && t.doc.is_signed() { "Checking the signatures…" } else { "This document is not signed.\n\nChoose Sign, then Sign Document, to sign it." };
        return crate::panels::empty(ui, s, text);
    }
    let mut act = None;
    ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.;
        for (i, g) in list.iter().enumerate() {
            let (icon, head, lines) = verdict(g);
            let a = egui::Frame::NONE.inner_margin(egui::Margin { left: 32, right: 8, top: 8, bottom: 8 }).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 3.;
                let c = s.look.text;
                let w = ui.available_width();
                if crate::words::needs_us(&head) {
                    s.say_wrapped(ui, &head, w, c);
                } else {
                    ui.label(RichText::new(&head).font(kit::strong(12.5)).color(c));
                }
                for l in &lines {
                    let c = s.look.weak;
                    s.say_wrapped(ui, l, w, c);
                }
                ui.add_space(2.);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.;
                    if let Some((page, ..)) = g.place
                        && ui.link("Show").on_hover_text(format!("On page {}", page + 1)).clicked()
                    {
                        act = Some(Do::Go(page));
                    }
                    if ui.link("Details").clicked() {
                        act = Some(Do::Details(i));
                    }
                    if g.trust != Trust::Known && !g.chain.is_empty() && ui.link("Trust").clicked() {
                        act = Some(Do::Trust(i));
                    }
                });
            });
            let r = a.response.rect;
            s.icons.paint(ui.painter(), icon, Rect::from_center_size(pos2(r.min.x + 17., r.min.y + 17.), vec2(20., 20.)), 1.);
            crate::theme::hline(ui.painter(), r.x_range(), r.max.y, s.look.edge.gamma_multiply(0.5));
        }
        for (name, id, page) in &open {
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 40.), Sense::click());
            kit::told(&resp, egui::Role::Button, &format!("Waiting for a signature: {name}"), false);
            if resp.hovered() {
                ui.painter().rect_filled(r, 0., s.look.pick);
            }
            s.icons.paint(ui.painter(), "sigfield", Rect::from_center_size(pos2(r.min.x + 17., r.center().y), vec2(20., 20.)), 1.);
            let p = ui.painter().clone();
            let (c, w) = (s.look.text, s.look.weak);
            s.say_at(&p, r.min + vec2(32., 5.), "Waiting for a signature", false, 12.5, r.width() - 40., c);
            s.say_at(&p, r.min + vec2(32., 21.), &format!("{name}, page {}", page + 1), false, 11., r.width() - 40., w);
            if resp.on_hover_text("Click to sign here").clicked() {
                act = Some(Do::Sign(*id));
            }
        }
    });
    match act {
        Some(Do::Go(page)) => {
            if let Some((_, _, r)) = list.iter().find_map(|g| g.place.filter(|p| p.0 == page)) {
                let m = t.doc.page_matrix(t.doc.page_ids()[page]);
                t.view().reveal(page, m.transform_rect_bbox(r));
            }
        }
        Some(Do::Details(i)) => details(app, &list[i]),
        Some(Do::Trust(i)) => trust(app, &list[i]),
        Some(Do::Sign(id)) => open_field(app, id),
        None => {}
    }
}

// ---- Commands ----------------------------------------------------------------------------

pub fn command(app: &mut App, c: Cmd) {
    match c {
        Cmd::MyIds => return app.show_dialog(Ids { card: 0, at: 0, h: Habits::load(), people: trusted(), person: 0, seen: CHANGES.load(Relaxed) }),
        Cmd::MySignature => return crate::ink::ask(app),
        _ => {}
    }
    app.finish_work();
    if c == Cmd::ValidateAll {
        let Some(t) = app.tab() else { return };
        if !t.doc.is_signed() {
            return app.say("This document is not signed.", false);
        }
        t.signs.asked = 0;
        t.panel = Some(Panel::Signatures);
        return;
    }
    let certify = c == Cmd::CertifyDocument;
    if !may(app, certify) {
        return;
    }
    let Some(t) = app.tab() else { return };
    let page = t.page();
    let (form, places) = (t.form(), t.places());
    // The next field that waits, from this page on.
    let mut open: Vec<(usize, Id)> = form
        .fields
        .iter()
        .filter(|f| f.kind == papermoth_core::forms::FieldKind::Sign && f.value.is_empty())
        .filter_map(|f| f.widgets.iter().find(|w| !w.hidden && w.rect.area() > 0.))
        .filter_map(|w| Some((*places.get(&w.page)?, w.id)))
        .collect();
    open.sort_by_key(|o| (o.0 < page, o.0));
    app.s.certify = certify;
    match open.first() {
        Some(o) => open_field(app, o.1),
        None => {
            app.s.tool = Tool::PlaceSign;
            app.say("Drag a box where the signature should go, or just click. Esc stops.", false);
        }
    }
}

/// Whether the document can be signed now; says why not.
fn may(app: &mut App, certify: bool) -> bool {
    let Some(t) = app.tab() else { return false };
    let ok = crate::state::allowed(t);
    let say = |app: &mut App, t: &str| {
        app.show_dialog(Say::new("Signing", t));
        false
    };
    if !(ok.fill || ok.change || ok.comment) {
        return say(app, "The author of this file does not allow signing it. With the owner's password you can: choose Secure, then Remove Password.");
    }
    if certify && t.doc.is_signed() {
        return say(app, "Certifying is for the author, before anyone else signs. This document is signed already, so add your signature with Sign Document instead.");
    }
    if t.signs.list.iter().any(|g| g.level == Some(1)) {
        return say(app, "This document is certified, and its author allows no changes at all. Signing it would make the certification invalid.");
    }
    true
}

/// A box was drawn for a new signature.
pub fn placed(app: &mut App, page: Id, r: kurbo::Rect) {
    app.s.tool = app.s.plain_tool();
    let certify = app.s.certify;
    if !may(app, certify) {
        return;
    }
    let Some(t) = app.tab() else { return };
    let size = if t.doc.rotation(page).rem_euclid(180) == 90 { (r.height(), r.width()) } else { (r.width(), r.height()) };
    let d = SignBox::new(t.id, Place::New(page, r), size, certify);
    app.show_dialog(d);
}

fn open_field(app: &mut App, id: Id) {
    let certify = app.s.certify;
    if !may(app, certify) {
        return;
    }
    let Some(t) = app.tab() else { return };
    let form = t.form();
    let Some((i, w)) = form.of.get(&id).copied() else { return };
    let f = &form.fields[i];
    let w = &f.widgets[w];
    let turn = t.doc.dress(id, f).turn;
    let size = if turn.rem_euclid(180) == 90 { (w.rect.height(), w.rect.width()) } else { (w.rect.width(), w.rect.height()) };
    if let Some(page) = t.places().get(&w.page).copied() {
        let r = t.doc.page_matrix(w.page).transform_rect_bbox(w.rect);
        t.view().reveal(page, r);
    }
    let d = SignBox::new(t.id, Place::Field(id), size, certify);
    app.show_dialog(d);
}

/// A signature field was clicked: show who signed, or sign.
pub fn field_clicked(app: &mut App, name: &str, id: Id) {
    let Some(t) = app.tab() else { return };
    let signed = t.form().fields.iter().any(|f| f.name == name && !f.value.is_empty());
    if !signed {
        app.s.certify = false;
        return open_field(app, id);
    }
    match t.signs.list.iter().find(|g| g.field_name == name).cloned() {
        Some(g) => details(app, &g),
        None => {
            t.panel = Some(Panel::Signatures);
        }
    }
}

// ---- What was chosen last time -----------------------------------------------------------

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Habits {
    /// The fingerprint of the ID used last.
    id: String,
    /// 0 is the name in letters; then come the signatures of the user.
    picture: usize,
    name: bool,
    date: bool,
    reason: bool,
    location: bool,
    labels: bool,
    why: String,
    place: String,
    contact: String,
    clock: bool,
    server: String,
}
impl Default for Habits {
    fn default() -> Self {
        Self {
            id: String::new(),
            picture: 0,
            name: true,
            date: true,
            reason: true,
            location: true,
            labels: true,
            why: String::new(),
            place: String::new(),
            contact: String::new(),
            clock: false,
            server: SERVERS[0].into(),
        }
    }
}
impl Habits {
    fn load() -> Self {
        platform::read_setting("sign.json").and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }
    fn save(&self) {
        platform::write_setting("sign.json", &serde_json::to_vec(self).unwrap_or_default());
    }
}
const SERVERS: [&str; 3] = ["http://timestamp.digicert.com", "http://timestamp.sectigo.com", "http://freetsa.org/tsr"];
const REASONS: [&str; 6] = [
    "I am the author of this document",
    "I agree to the terms of this document",
    "I approve this document",
    "I have reviewed this document",
    "I attest to the accuracy of this document",
    "I have received this document",
];
const LEVELS: [(&str, &str); 3] = [
    ("Nothing at all", "Its author allows no changes."),
    ("Fill in the form and sign", "Its author allows filling in the form and signing."),
    ("Fill in the form, sign and comment", "Its author allows filling in the form, signing and comments."),
];

fn server(ui: &mut Ui, h: &mut Habits) {
    ui.horizontal(|ui| {
        ui.add(egui::TextEdit::singleline(&mut h.server).desired_width(ui.available_width() - 44.).hint_text("http://")).accessible_name("Address");
        let r = kit::combo("servers").selected_text("").width(10.).show_ui(ui, |ui| {
            for x in SERVERS {
                if ui.selectable_label(h.server == x, x).clicked() {
                    h.server = x.into();
                }
            }
        });
        r.response.accessible_name("Known time servers");
    });
}

// ---- Asking what goes into a signature ---------------------------------------------------

struct SignBox {
    tab: u64,
    place: Place,
    size: (f64, f64),
    hidden: bool,
    certify: bool,
    level: usize,
    at: usize,
    /// How many IDs there were, to notice a new one.
    count: usize,
    password: String,
    see: bool,
    focus: bool,
    why: String,
    h: Habits,
    tex: Option<(u64, egui::TextureHandle, egui::Vec2)>,
}

impl SignBox {
    fn new(tab: u64, place: Place, size: (f64, f64), certify: bool) -> Self {
        let h = Habits::load();
        let v = ids();
        let at = v.iter().position(|i| print(&i.cert) == h.id).or_else(|| v.iter().position(|i| !i.over())).unwrap_or(0);
        Self {
            tab,
            place,
            size: (size.0.max(1.), size.1.max(1.)),
            hidden: false,
            certify,
            level: 1,
            at,
            count: v.len(),
            password: String::new(),
            see: false,
            focus: false,
            why: String::new(),
            h,
            tex: None,
        }
    }
    fn face(&self, app: &mut App) -> Face {
        let file = self.h.picture.checked_sub(1).and_then(|i| app.s.prefs.signs.get(i)).map(|s| s.file.clone());
        Face {
            picture: file.and_then(|f| app.s.stamp_file(&f)),
            name: self.h.name,
            date: self.h.date,
            reason: self.h.reason,
            location: self.h.location,
            labels: self.h.labels,
        }
    }
    fn preview(&mut self, ui: &mut Ui, app: &mut App, cert: Option<&Cert>, size: egui::Vec2) {
        let (area, _) = ui.allocate_exact_size(size, Sense::hover());
        ui.painter().rect(area, 0., egui::Color32::WHITE, Stroke::new(1., app.s.look.edge), StrokeKind::Inside);
        let Some(cert) = cert else { return };
        let mut k = rustc_hash::FxHasher::default();
        let h = &self.h;
        (h.picture, h.name, h.date, h.reason, h.location, h.labels, &h.why, &h.place, self.at, papermoth_core::unix_time() / 60).hash(&mut k);
        (cert.print(), app.s.prefs.signs.len()).hash(&mut k);
        let k = k.finish();
        if self.tex.as_ref().is_none_or(|t| t.0 != k) {
            let (w, h) = self.size;
            let mut d = Doc::blank();
            let p = d.insert_blank(0, w, h);
            let f = sign::draw_face(&mut d, &self.face(app), cert, &self.h.why, &self.h.place, papermoth_core::unix_time(), w, h);
            d.stamp_page(p, f, kurbo::Affine::IDENTITY, false, None);
            let z = ((size.x as f64 - 12.) / w).min((size.y as f64 - 12.) / h).min(2.5);
            let t = app.s.service.painter.whole(&d, p, z * app.s.ctx.pixels_per_point() as f64, &Paint { paper: false, ..Default::default() });
            let t = app.s.ctx.load_texture("signature", crate::service::image(t, false), egui::TextureOptions::LINEAR);
            self.tex = Some((k, t, vec2((w * z) as f32, (h * z) as f32)));
        }
        if let Some((_, t, z)) = &self.tex {
            let r = Rect::from_center_size(area.center(), *z);
            ui.painter().rect_stroke(r.expand(1.), 0., Stroke::new(1., egui::Color32::from_gray(215)), StrokeKind::Outside);
            ui.painter().image(t.id(), r, Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)), egui::Color32::WHITE);
        }
    }
    /// Ask for the file and sign. False when the user thinks again.
    fn go(&self, app: &mut App, b: Bearer) -> bool {
        let Some(t) = app.tabs.iter().find(|t| t.id == self.tab) else { return true };
        let folder = t.path.as_ref().and_then(|p| p.parent()).map_or(app.s.prefs.last_folder.clone(), |p| p.to_path_buf());
        let name = stem(&t.name);
        let name = if name.ends_with(" signed") { name + ".pdf" } else { name + " signed.pdf" };
        let job = Job {
            tab: self.tab,
            place: if self.hidden { Place::Hidden } else { self.place },
            face: self.face(app),
            level: self.certify.then_some(self.level as u8 + 1),
            h: self.h.clone(),
            bearer: b,
        };
        let sure = Arc::new(AtomicBool::new(false));
        let yes = sure.clone();
        platform::ask_save(app, Ask::new("Save the Signed Document", &[platform::PDF]).named(&name).within(&folder), move |app, p| {
            yes.store(true, Relaxed);
            job.start(app, p);
        });
        sure.load(Relaxed)
    }
}

struct Job {
    tab: u64,
    place: Place,
    face: Face,
    level: Option<u8>,
    h: Habits,
    bearer: Bearer,
}
impl Job {
    fn start(self, app: &mut App, p: PathBuf) {
        let backups = app.s.prefs.backups;
        let Some(t) = app.tabs.iter_mut().find(|t| t.id == self.tab) else { return };
        let (id, doc, password) = (t.id, t.doc.clone(), t.password.clone());
        let same = t.path.as_deref() == Some(&p);
        let first = same && !t.kept && backups;
        t.kept |= same;
        let rev = doc.rev();
        let mut job = Some(self);
        app.s.service.task("Signing", 0, move |_, _| {
            let Some(j) = job.take() else { return crate::service::nothing() };
            let r = j.sign(&doc, &p, first, &password);
            let (p, password) = (p.clone(), password.clone());
            Some(Box::new(move |app: &mut App| match r {
                Ok((size, d)) => {
                    let Some(i) = app.tabs.iter().position(|t| t.id == id) else { return };
                    let t = &mut app.tabs[i];
                    let who = d.is_signed();
                    if t.doc.rev() == rev {
                        t.reload(d);
                        t.password = password;
                        t.bytes = size;
                        t.path = Some(p.clone());
                        t.name = platform::file_name(&p);
                        t.mark_saved();
                        platform::forget_recovery(id);
                        app.remember(i);
                        app.title();
                    } else {
                        // It was changed meanwhile, so the signed one gets a tab of its own.
                        app.add_tab(d, &platform::file_name(&p), Some(p.clone()), &password);
                    }
                    if who {
                        app.say(&format!("Signed and saved as {}.", platform::file_name(&p)), false);
                    }
                }
                Err(e) => app.show_dialog(Say::new("Not Signed", &e)),
            }))
        });
    }
    fn sign(&self, doc: &Doc, p: &PathBuf, first: bool, password: &str) -> Result<(usize, Doc), String> {
        let clock = |q: &[u8]| platform::post(&self.h.server, "application/timestamp-query", q);
        let b = &self.bearer;
        let bytes = sign::sign(doc, &Wish {
            cert: &b.cert,
            chain: &b.chain,
            sign: &|d| b.sign(d),
            clock: if self.h.clock { Some(&clock) } else { None },
            place: self.place,
            face: self.face.clone(),
            reason: self.h.why.clone(),
            location: self.h.place.clone(),
            contact: self.h.contact.clone(),
            level: self.level,
            time: papermoth_core::unix_time(),
        })?;
        if first {
            let _ = platform::keep_original(p);
        }
        let error = |e: std::io::Error| plain_error(&e, &platform::file_name(p));
        platform::write_file(p, &bytes).map_err(error)?;
        let size = bytes.len();
        // What is on the disk is what counts from now on.
        let data = if cfg!(target_arch = "wasm32") { bytes.into() } else { platform::load(p).map_err(error)? };
        let d = Doc::open(data, password).map_err(|_| "The signed file cannot be read back.".to_string())?;
        Ok((size, d))
    }
}

fn print(c: &Cert) -> String {
    c.print().iter().map(|b| format!("{b:02x}")).collect()
}

impl Dialog for SignBox {
    fn title(&self) -> String {
        if self.certify { "Certify Document".into() } else { "Sign Document".into() }
    }
    fn width(&self) -> f32 {
        600.
    }
    fn show(&mut self, ui: &mut Ui, app: &mut App) -> bool {
        const W: f32 = 74.;
        let v = ids();
        if v.len() > self.count {
            // The one just made or added is the one to use.
            self.at = v.len() - 1;
            self.focus = false;
        }
        self.count = v.len();
        if v.is_empty() {
            let c = app.s.look.text;
            let w = ui.available_width();
            app.s.say_wrapped(
                ui,
                "To sign, you need a digital ID: a secret key that only you have, and a certificate that says whose it is.\n\nYou can make one now. It proves that the document has not been changed since you signed it, but nobody else confirms who you are. If a bank, an employer or a certificate company gave you an ID, use its file (.p12 or .pfx).",
                w,
                c,
            );
            return match buttons(ui, &["Make an ID…", "Use a File…", "Cancel"], true) {
                Some(0) => {
                    app.show_dialog(NewId::new(app.s.prefs.author.clone()));
                    false
                }
                Some(1) => {
                    add_file(app);
                    false
                }
                Some(_) => true,
                None => false,
            };
        }
        self.at = self.at.min(v.len() - 1);
        let me = &v[self.at];
        kit::row(ui, W, "Sign as", |ui| {
            let all: Vec<String> = v.iter().map(|x| x.title()).collect();
            let w = ui.available_width() - 190.;
            if let Some(i) = kit::choose(ui, &app.s, "Sign as", w, &me.title(), &all, Some(self.at)) {
                self.at = i;
                self.password.clear();
                self.why.clear();
            }
            if ui.button("New ID…").clicked() {
                app.show_dialog(NewId::new(app.s.prefs.author.clone()));
            }
            if ui.button("From File…").clicked() {
                add_file(app);
            }
        });
        if !me.kept.open {
            kit::row(ui, W, "Password", |ui| {
                let r = ui.add(egui::TextEdit::singleline(&mut self.password).password(!self.see).desired_width(ui.available_width() - 190.));
                dialogs::first(ui, &r, &mut self.focus);
                ui.checkbox(&mut self.see, "Show it");
            });
        }
        ui.add_space(4.);
        kit::heading(ui, &app.s, "How it looks");
        ui.checkbox(&mut self.hidden, "Leave the page as it is, without a visible signature");
        if !self.hidden {
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(212.);
                    let mut names = vec!["My name in letters".to_string()];
                    names.extend(app.s.prefs.signs.iter().map(|s| s.name.clone()));
                    self.h.picture = self.h.picture.min(names.len() - 1);
                    if let Some(i) = kit::choose(ui, &app.s, "Signature", 200., &names[self.h.picture], &names, Some(self.h.picture)) {
                        self.h.picture = i;
                    }
                    if ui.button("Draw or Add My Signature…").clicked() {
                        crate::ink::make(app, false);
                    }
                    ui.add_space(4.);
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.set_width(96.);
                            ui.checkbox(&mut self.h.name, "Name");
                            ui.checkbox(&mut self.h.date, "Date");
                            ui.checkbox(&mut self.h.labels, "Labels");
                        });
                        ui.vertical(|ui| {
                            ui.checkbox(&mut self.h.reason, "Reason");
                            ui.checkbox(&mut self.h.location, "Location");
                        });
                    });
                });
                let w = ui.available_width();
                self.preview(ui, app, Some(&me.cert), vec2(w, 128.));
            });
        }
        kit::heading(ui, &app.s, "What it says");
        kit::row(ui, W, "Reason", |ui| {
            ui.add(egui::TextEdit::singleline(&mut self.h.why).desired_width(ui.available_width() - 44.).hint_text("Not needed")).accessible_name("Reason");
            kit::combo("reasons").selected_text("").width(10.).show_ui(ui, |ui| {
                for x in REASONS {
                    if ui.selectable_label(self.h.why == x, x).clicked() {
                        self.h.why = x.into();
                    }
                }
            }).response.accessible_name("Usual reasons");
        });
        kit::row(ui, W, "Location", |ui| {
            ui.add(egui::TextEdit::singleline(&mut self.h.place).desired_width(170.).hint_text("Not needed")).accessible_name("Location");
            ui.add_space(10.);
            ui.label("Contact");
            ui.add(egui::TextEdit::singleline(&mut self.h.contact).desired_width(ui.available_width()).hint_text("Not needed")).accessible_name("Contact");
        });
        if self.certify {
            kit::heading(ui, &app.s, "What others may still do");
            for (i, l) in LEVELS.iter().enumerate() {
                ui.radio_value(&mut self.level, i, l.0);
            }
        }
        ui.add_space(4.);
        ui.checkbox(&mut self.h.clock, "Have a time server confirm when it was signed");
        if self.h.clock {
            kit::row(ui, W, "Address", |ui| server(ui, &mut self.h));
            ui.weak("Only a fingerprint of the signature goes there, nothing of the document.");
        }
        if me.over() {
            problem(ui, &format!("This ID was valid until {}. Others will be told so.", day(me.cert.to)));
        }
        problem(ui, &self.why);
        match buttons(ui, &["Sign and Save…", "Cancel"], me.kept.open || !self.password.is_empty()) {
            Some(0) => {
                self.h.id = print(&me.cert);
                self.h.save();
                match me.open(&self.password) {
                    Ok(b) => {
                        self.why.clear();
                        self.go(app, b)
                    }
                    Err(P12Error::Password) => {
                        self.why = "That is not the password of this ID.".into();
                        self.password.clear();
                        self.focus = false;
                        false
                    }
                    Err(_) => {
                        self.why = "This ID cannot be read any more. Add it again from its file.".into();
                        false
                    }
                }
            }
            Some(_) => true,
            None => false,
        }
    }
}

fn day(t: i64) -> String {
    when(Some(t)).split(',').next().unwrap_or_default().to_string()
}

// ---- Making and adding IDs ---------------------------------------------------------------

struct NewId {
    who: Person,
    pw: [String; 2],
    years: i64,
    focus: bool,
}
impl NewId {
    fn new(name: String) -> Self {
        Self { who: Person { name, ..Default::default() }, pw: Default::default(), years: 5, focus: false }
    }
}
impl Dialog for NewId {
    fn title(&self) -> String {
        "New Digital ID".into()
    }
    fn width(&self) -> f32 {
        440.
    }
    fn show(&mut self, ui: &mut Ui, app: &mut App) -> bool {
        const W: f32 = 118.;
        let r = kit::entry(ui, W, "Name", &mut self.who.name);
        dialogs::first(ui, &r, &mut self.focus);
        kit::entry(ui, W, "Email", &mut self.who.email);
        kit::entry(ui, W, "Company", &mut self.who.company);
        kit::row(ui, W, "Country", |ui| {
            ui.add(egui::TextEdit::singleline(&mut self.who.country).desired_width(46.).char_limit(2).hint_text("AE")).accessible_name("Country, two letters");
            ui.weak("two letters");
        });
        let unit = if self.years == 1 { " year" } else { " years" };
        kit::row(ui, W, "Valid for", |ui| ui.add(egui::DragValue::new(&mut self.years).range(1..=20).suffix(unit)));
        ui.add_space(6.);
        kit::row(ui, W, "Password", |ui| ui.add(egui::TextEdit::singleline(&mut self.pw[0]).password(true).desired_width(f32::INFINITY)));
        kit::row(ui, W, "The same again", |ui| ui.add(egui::TextEdit::singleline(&mut self.pw[1]).password(true).desired_width(f32::INFINITY)));
        ui.weak("You type it each time you sign. Nobody can find it out for you, so write it down somewhere safe. Without one, anyone who uses this computer can sign as you.");
        let same = self.pw[0] == self.pw[1];
        problem(ui, if !same && !self.pw[1].is_empty() { "The two passwords are not the same." } else { "" });
        match buttons(ui, &["Make ID", "Cancel"], !self.who.name.trim().is_empty() && same) {
            Some(0) => {
                let (who, pw, years) = (self.who.clone(), self.pw[0].clone(), self.years);
                app.s.service.task("Making your ID", 0, move |_, _| {
                    let key = Key::new();
                    let now = papermoth_core::unix_time();
                    let r = own_cert(&who, &key, now - 3600, now + years * 31_556_952).map(|cert| add_id(&Bearer { key, cert, chain: vec![] }, &pw));
                    Some(Box::new(move |app: &mut App| match r {
                        Ok(()) => app.say("Your ID is ready.", false),
                        Err(e) => app.say(&e, true),
                    }))
                });
                true
            }
            Some(_) => true,
            None => false,
        }
    }
}

/// Take an ID from its file.
fn add_file(app: &mut App) {
    let a = Ask::new("Choose Your Digital ID", &[KEYS]);
    platform::ask_open(app, a, false, |app, v| {
        let Some(f) = v.into_iter().next() else { return };
        let Some(b) = bytes(app, &f) else { return };
        let take = move |app: &mut App, pw: &str| match Bearer::read_p12(&b, pw) {
            Ok(b) => {
                add_id(&b, pw);
                app.say(&format!("The ID of {} was added.", b.cert.name()), false);
                true
            }
            Err(P12Error::Password) => false,
            Err(P12Error::NoKey) => {
                app.show_dialog(Say::new("Not an ID", "There is a certificate in this file, but not the secret key that belongs to it, so it cannot sign. Export the ID again, together with its private key."));
                true
            }
            Err(P12Error::Bad) => {
                app.show_dialog(Say::new("Not an ID", "This file cannot be read as a digital ID. IDs come in files that end in .p12 or .pfx."));
                true
            }
        };
        // Some have no password.
        if !take(app, "") {
            app.show_dialog(Password::new(&f.name, take));
        }
    });
}

fn bytes(app: &mut App, f: &Picked) -> Option<Vec<u8>> {
    match f.read() {
        Ok(d) => Some(d),
        Err(e) => {
            app.say(&plain_error(&e, &f.name), true);
            None
        }
    }
}

/// The IDs of the user, the people they trust, and the time server.
struct Ids {
    card: usize,
    at: usize,
    h: Habits,
    people: Vec<Cert>,
    person: usize,
    /// The state of the list when it was read.
    seen: u64,
}

/// A list of names to choose from.
fn names(ui: &mut Ui, app: &mut App, size: egui::Vec2, v: &[(String, bool)], at: &mut usize) {
    let (area, _) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter().rect(area, 0., app.s.look.field, Stroke::new(1., app.s.look.edge), StrokeKind::Inside);
    let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(area.shrink(1.)));
    ScrollArea::vertical().auto_shrink([false, false]).show(&mut inner, |ui| {
        ui.spacing_mut().item_spacing.y = 0.;
        for (i, (n, ok)) in v.iter().enumerate() {
            let (q, r) = ui.allocate_exact_size(vec2(ui.available_width(), 24.), Sense::click());
            r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, i == *at, n));
            if i == *at {
                ui.painter().rect_filled(q, 0., app.s.look.pick);
            } else if r.hovered() {
                ui.painter().rect_filled(q, 0., app.s.look.hot.0);
            }
            let c = if *ok { app.s.look.text } else { app.s.look.weak };
            let p = ui.painter().clone();
            app.s.say_at(&p, q.min + vec2(8., 5.), n, false, 12.5, q.width() - 14., c);
            if r.clicked() {
                *at = i;
            }
        }
    });
}

fn facts(ui: &mut Ui, app: &App, c: &Cert, h: f32) {
    ScrollArea::vertical().id_salt("facts").max_height(h).min_scrolled_height(h).auto_shrink([false, false]).show(ui, |ui| {
        for (k, v) in c.facts(&day) {
            let v = match v.as_str() {
                // Fingerprints are read aloud in groups.
                x if x.len() > 60 && x.split(' ').all(|p| p.len() == 2) => x.split(' ').collect::<Vec<_>>().chunks(2).map(|c| c.concat()).collect::<Vec<_>>().join(" "),
                x => x.to_string(),
            };
            kit::fact(ui, &app.s, 112., &k, &v);
        }
    });
}

impl Dialog for Ids {
    fn title(&self) -> String {
        "Digital IDs".into()
    }
    fn width(&self) -> f32 {
        620.
    }
    fn show(&mut self, ui: &mut Ui, app: &mut App) -> bool {
        kit::cards(ui, &app.s, &mut self.card, &["My IDs", "People I Trust", "Time Server"]);
        const H: f32 = 250.;
        match self.card {
            0 => {
                let v = ids();
                let list: Vec<(String, bool)> = v.iter().map(|i| (i.cert.name(), !i.over())).collect();
                self.at = self.at.min(v.len().saturating_sub(1));
                ui.horizontal_top(|ui| {
                    names(ui, app, vec2(200., H), &list, &mut self.at);
                    ui.add_space(8.);
                    ui.vertical(|ui| match v.get(self.at) {
                        Some(i) => facts(ui, app, &i.cert, H),
                        None => {
                            ui.weak("You have no digital ID yet. With one you can sign documents so that everybody can see that they have not been changed since.");
                        }
                    });
                });
                ui.add_space(6.);
                ui.horizontal(|ui| {
                    if ui.button("New…").clicked() {
                        app.show_dialog(NewId::new(app.s.prefs.author.clone()));
                    }
                    if ui.button("Add from File…").clicked() {
                        add_file(app);
                    }
                    let me = v.get(self.at);
                    ui.add_enabled_ui(me.is_some(), |ui| {
                        if ui.button("Save Certificate…").on_hover_text("For others, so that they can check and trust your signature").clicked()
                            && let Some(i) = me
                        {
                            crate::panels::save_bytes(app, &format!("{}.cer", i.cert.name()), i.cert.der.clone());
                        }
                        if ui.button("Save a Copy…").on_hover_text("The whole ID with its secret key, to use it on another computer. Keep it to yourself.").clicked()
                            && let Some(b) = me.and_then(|i| unpack(&i.kept.p12))
                        {
                            crate::panels::save_bytes(app, &format!("{}.p12", list[self.at].0), b);
                        }
                        if ui.button("Remove…").clicked()
                            && let Some(i) = me
                        {
                            let c = i.cert.clone();
                            app.show_dialog(Choose::new(
                                "Remove This ID",
                                &format!("Remove the ID of {}? Without a copy of it nobody can ever sign with it again. Documents that are signed already stay signed.", c.name()),
                                &["Remove", "Cancel"],
                                move |_, k| {
                                    if k == 0 {
                                        change_ids(|v| v.retain(|i| i.cert != c));
                                    }
                                },
                            ));
                        }
                    });
                });
            }
            1 => {
                let list: Vec<(String, bool)> = self.people.iter().map(|c| (c.name(), c.to >= papermoth_core::unix_time())).collect();
                ui.horizontal_top(|ui| {
                    names(ui, app, vec2(200., H), &list, &mut self.person);
                    ui.add_space(8.);
                    ui.vertical(|ui| match self.people.get(self.person) {
                        Some(c) => facts(ui, app, c, H),
                        None => {
                            ui.weak("Nobody yet. Papermoth trusts those your computer trusts. When someone else signs, you can say in the Signatures panel that you know them; they are then listed here. You can also add a certificate they sent you.");
                        }
                    });
                });
                ui.add_space(6.);
                ui.horizontal(|ui| {
                    if ui.button("Add from File…").clicked() {
                        platform::ask_open(app, Ask::new("Choose a Certificate", &[CARDS]), false, |app, v| {
                            let Some(f) = v.into_iter().next() else { return };
                            let Some(b) = bytes(app, &f) else { return };
                            match Cert::read_all(&b).into_iter().next() {
                                Some(c) => ask_trust(app, c, None),
                                None => app.say("There is no certificate in this file.", true),
                            }
                        });
                    }
                    if ui.add_enabled(self.person < self.people.len(), egui::Button::new("Remove")).clicked() {
                        let c = self.people.remove(self.person);
                        change_trusted(|v| v.retain(|x| *x != c));
                        self.person = self.person.min(self.people.len().saturating_sub(1));
                        again(app);
                    }
                });
                // Someone may have been added a moment ago.
                let now = CHANGES.load(Relaxed);
                if self.seen != now {
                    self.seen = now;
                    self.people = trusted();
                }
            }
            _ => {
                ui.set_min_height(H + 30.);
                let (c, w) = (app.s.look.text, ui.available_width());
                app.s.say_wrapped(
                    ui,
                    "The time in a signature comes from the clock of your own computer, which anyone could set wrongly. A time server is an independent witness: it confirms the moment with a signature of its own, so that yours can still be checked after your ID has run out.

Papermoth never contacts one unless you tick the box when you sign. It then sends a fingerprint of your signature, nothing of the document.",
                    w,
                    c,
                );
                ui.add_space(8.);
                ui.checkbox(&mut self.h.clock, "Use a time server when I sign");
                kit::row(ui, 74., "Address", |ui| server(ui, &mut self.h));
            }
        }
        let r = buttons(ui, &["Close"], true).is_some();
        if r {
            self.h.save();
        }
        r
    }
}

// ---- Trust and details -------------------------------------------------------------------

fn trust(app: &mut App, g: &Signature) {
    let Some(c) = g.chain.first().cloned() else { return };
    ask_trust(app, c, g.chain.get(1..).and_then(|v| v.last()).cloned());
}

/// `top` is the one who vouches for this person, if there is one.
fn ask_trust(app: &mut App, c: Cert, top: Option<Cert>) {
    let mark: Vec<String> = c.print().chunks(2).map(|b| format!("{:02X}{:02X}", b[0], b[1])).collect();
    let mark = mark.chunks(8).map(|c| c.join(" ")).collect::<Vec<_>>().join("\n");
    let text = format!(
        "Trust signatures of {} from now on?\n\nAnyone can make an ID with any name. To be sure that this one is really theirs, ask them on the phone to read you its fingerprint:\n\n{mark}",
        c.name()
    );
    let mut names = vec!["Trust This Signer".to_string()];
    if let Some(t) = &top {
        names.push(format!("Trust All from {}", t.name()));
    }
    names.push("Cancel".into());
    let n: Vec<&str> = names.iter().map(String::as_str).collect();
    app.show_dialog(Choose::new("Trust", &text, &n, move |app, k| {
        let c = match (k, top) {
            (0, _) => c,
            (1, Some(t)) => t,
            _ => return,
        };
        change_trusted(|v| {
            if !v.contains(&c) {
                v.push(c);
            }
        });
        again(app);
    }));
}

fn details(app: &mut App, g: &Signature) {
    app.show_dialog(Details { g: g.clone(), at: 0 });
}

struct Details {
    g: Signature,
    at: usize,
}
impl Dialog for Details {
    fn title(&self) -> String {
        "Signature".into()
    }
    fn width(&self) -> f32 {
        600.
    }
    fn show(&mut self, ui: &mut Ui, app: &mut App) -> bool {
        let g = &self.g;
        let (icon, head, lines) = verdict(g);
        ui.horizontal_top(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2(30., 24.), Sense::hover());
            app.s.icons.paint(ui.painter(), icon, Rect::from_min_size(r.min, vec2(24., 24.)), 1.);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 4.;
                let (c, w) = (app.s.look.text, ui.available_width());
                if crate::words::needs_us(&head) {
                    app.s.say_wrapped(ui, &head, w, c);
                } else {
                    ui.label(RichText::new(&head).font(kit::strong(13.5)).color(c));
                }
                for l in &lines {
                    app.s.say_wrapped(ui, l, w, c);
                }
                if g.hash.is_some_and(|h| h.weak()) {
                    app.s.say_wrapped(ui, "It was made in an old way that is no longer safe against forgery.", w, c);
                }
                if g.state == State::Good {
                    let c = app.s.look.weak;
                    app.s.say_wrapped(ui, "Papermoth does not ask over the internet whether the certificate was withdrawn since.", w, c);
                }
            });
        });
        if !g.chain.is_empty() {
            ui.add_space(4.);
            kit::heading(ui, &app.s, "Certificates");
            let list: Vec<(String, bool)> = g.chain.iter().map(|c| (c.name(), true)).collect();
            ui.horizontal_top(|ui| {
                names(ui, app, vec2(190., 190.), &list, &mut self.at);
                ui.add_space(8.);
                ui.vertical(|ui| {
                    if let Some(c) = self.g.chain.get(self.at) {
                        facts(ui, app, c, 190.);
                    }
                });
            });
        }
        let g = &self.g;
        ui.add_space(6.);
        ui.horizontal(|ui| {
            if let Some(c) = g.chain.get(self.at)
                && ui.button("Save Certificate…").clicked()
            {
                crate::panels::save_bytes(app, &format!("{}.cer", c.name()), c.der.clone());
            }
            if g.trust != Trust::Known && !g.chain.is_empty() && ui.button("Trust…").clicked() {
                trust(app, g);
            }
            let Some(t) = app.tabs.get(app.now) else { return };
            let (doc, title, password, yes) = (t.doc.clone(), t.name.clone(), t.password.clone(), crate::state::allowed(t).change);
            let whole = doc.file().as_ref().len();
            if g.state == State::Good && g.end + 16 < whole && ui.button("Open What Was Signed").on_hover_text("The document exactly as it was when this signature was made").clicked() {
                let v = papermoth_core::versions::Version { len: g.end, pages: 0, when: None, signed: vec![] };
                let name = format!("{} as signed.pdf", stem(&title));
                match papermoth_core::versions::open(&doc, &v, &password) {
                    Some(d) => {
                        app.add_tab(d, &name, None, "");
                    }
                    None => app.say("The signed version cannot be opened.", true),
                }
            }
            if yes && ui.button("Remove Signature…").clicked() {
                let g = g.clone();
                app.show_dialog(Choose::new(
                    "Remove Signature",
                    &format!("Take the signature of {} out of this document? Its place stays, ready for a new one. You can undo this.", g.who),
                    &["Remove", "Cancel"],
                    move |app, k| {
                        if k == 0
                            && let Some(t) = app.tab()
                        {
                            t.change("Remove Signature", crate::tab::Touch::All, |d| sign::clear(d, &g));
                            again(app);
                        }
                    },
                ));
            }
        });
        buttons(ui, &["Close"], true).is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use papermoth_core::sign::Later;

    fn made(state: State, trust: Trust, later: Later) -> Signature {
        Signature {
            field: Id::new(1),
            field_name: "Signature1".into(),
            place: None,
            purpose: Purpose::Sign,
            who: "Ada Lovelace".into(),
            reason: String::new(),
            location: String::new(),
            contact: String::new(),
            said: None,
            stamped: None,
            state,
            later,
            level: None,
            chain: vec![],
            trust,
            expired: false,
            hash: None,
            end: 0,
        }
    }

    #[test]
    fn plain_words() {
        let good = made(State::Good, Trust::Known, Later::default());
        let odd = made(State::Good, Trust::Own, Later::default());
        let bad = made(State::Changed, Trust::Known, Later::default());
        let after = made(State::Good, Trust::Known, Later { pages: vec![2], ..Default::default() });
        assert_eq!(verdict(&good).0, "ok");
        assert_eq!(verdict(&odd).0, "warn");
        assert_eq!(verdict(&bad).0, "cross");
        assert_eq!(verdict(&after).2[0], "Changed after signing: page 3 changed.");
        assert_eq!(summary(&[good.clone()], false).1, "Signed, and the signature is valid.");
        assert_eq!(summary(&[good.clone(), good.clone()], false).0, "certificate");
        assert_eq!(summary(&[good.clone(), odd], false).0, "warn");
        assert_eq!(summary(&[good.clone(), after], false).1, "This document was changed after it was signed.");
        assert!(summary(&[good, bad], true).1.ends_with("not saved yet."));
    }
}
