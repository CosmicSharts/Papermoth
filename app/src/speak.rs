//! Reading aloud with the voices of the computer itself. The word being spoken is lit on the page.

use crate::act::Sel;
use crate::app::App;
use crate::command::Cmd;
use crate::kit;
use crate::platform;
use crate::theme::{hline, shade};
use crate::view::Spot;
use egui::{Align, Layout, Ui, vec2};
use papermoth_core::text::PageText;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::OnceLock;

pub const HEIGHT: f32 = 31.;
const FILE: &str = "speak.json";

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
struct Set {
    speed: f32,
    /// The voice chosen for each language.
    voices: BTreeMap<String, String>,
}
impl Default for Set {
    fn default() -> Self {
        Self { speed: 1., voices: BTreeMap::new() }
    }
}
fn set() -> Set {
    platform::read_setting(FILE).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

/// A stretch that is given to the voice at once: a paragraph, or some sentences of a long one.
#[derive(Clone, Debug)]
struct Part {
    text: String,
    /// The letter on the page behind each unit of UTF-16, in which voices count.
    from: Vec<u32>,
    lang: &'static str,
}

/// Where the voice is.
pub struct Reading {
    pub page: usize,
    pub word: Range<usize>,
    pub to_end: bool,
    /// Nothing beyond this place: page and letter.
    last: Option<(usize, usize)>,
    parts: Vec<Part>,
    at: usize,
    /// The voice was started this far into the part.
    skip: usize,
    paused: bool,
    /// Titles at the edge of the page before; they are not read on every page.
    edges: Vec<String>,
    rev: u64,
    seen: Option<Spot>,
    follow: bool,
    voice: Option<voice::Voice>,
    set: Set,
}
impl Reading {
    pub fn on_page(&self, page: usize) -> Option<Range<usize>> {
        (page == self.page && !self.word.is_empty()).then(|| self.word.clone())
    }
    fn say(&mut self, ctx: &egui::Context) {
        let Some(p) = self.parts.get(self.at) else { return };
        let mut n = 0;
        let rest: String = p.text.chars().skip_while(|c| { let go = n < self.skip; n += c.len_utf16(); go }).collect();
        let id = self.set.voices.get(p.lang).cloned().or_else(|| best(p.lang));
        self.voice = voice::Voice::say(ctx, &rest, p.lang, id.as_deref(), self.set.speed);
        self.paused = false;
        self.word = if voice::WORDS { 0..0 } else { span(p, 0..p.from.len()) };
    }
    /// Begin again at the word that was being spoken, with another voice or speed.
    fn renew(&mut self, ctx: &egui::Context) {
        if let Some(p) = self.parts.get(self.at) {
            self.skip = p.from.iter().position(|i| *i as usize >= self.word.start).unwrap_or(0);
        }
        self.say(ctx);
    }
}
fn span(p: &Part, r: Range<usize>) -> Range<usize> {
    let v = &p.from[r.start.min(p.from.len())..r.end.min(p.from.len())];
    match (v.iter().min(), v.iter().max()) {
        (Some(a), Some(b)) => *a as usize..*b as usize + 1,
        _ => 0..0,
    }
}

pub fn command(app: &mut App, c: Cmd) {
    if c == Cmd::StopReading {
        return stop(app);
    }
    let here = c == Cmd::ReadFromHere;
    let to_end = here || c == Cmd::ReadToEnd;
    if let Some(r) = app.tab().and_then(|t| t.reading.as_mut())
        && r.to_end == to_end
        && !here
    {
        return pause(r);
    }
    stop(app);
    if !voice::here() {
        return app.say("This computer has no program that can speak. On Linux, install “speech-dispatcher” or “espeak-ng”.", true);
    }
    let Some((t, s)) = app.both() else { return };
    let n = t.doc.page_count();
    // What is selected, or the page; to the end from the selection or the page on.
    let (from, last) = match &t.sel {
        // From the word that was clicked with the right button.
        _ if here => {
            let page = match s.aim {
                Some(crate::act::Aim::Words(i) | crate::act::Aim::Page(i)) => i.min(n - 1),
                _ => t.page(),
            };
            let id = t.page_id(page);
            let x = t.text_now(&mut s.service, id).0;
            let at = x.letter_at(s.aim_at).or_else(|| x.hit(s.aim_at)).unwrap_or(0);
            ((page, x.word_at(at).start), None)
        }
        Sel::Words { a, b } if a != b => {
            let (a, b) = if a < b { (*a, *b) } else { (*b, *a) };
            (a, (!to_end).then_some(b))
        }
        _ => ((t.page(), 0), (!to_end).then_some((t.page(), usize::MAX))),
    };
    let mut r = Reading {
        page: from.0,
        word: 0..0,
        to_end,
        last,
        parts: vec![],
        at: 0,
        skip: 0,
        paused: false,
        edges: vec![],
        rev: 0,
        seen: None,
        follow: true,
        voice: None,
        set: set(),
    };
    let mut start = from.1;
    while r.page < n {
        let id = t.page_id(r.page);
        let x = t.text_now(&mut s.service, id).0;
        r.rev = t.rev(id);
        r.parts = page_parts(&mut r, &x, start);
        if !r.parts.is_empty() || !to_end && last.is_none_or(|l| r.page >= l.0) {
            break;
        }
        r.page += 1;
        start = 0;
    }
    if r.parts.is_empty() {
        let scan = t.doc.page_ids().get(from.0).is_some_and(|p| t.text_now(&mut s.service, *p).0.is_empty());
        return app.say(if scan { "There are no words to read. If this is a scan, use Recognize Text first." } else { "There is nothing to read here." }, true);
    }
    r.say(&s.ctx);
    t.reading = Some(r);
}
fn pause(r: &mut Reading) {
    r.paused ^= true;
    if let Some(v) = &mut r.voice {
        v.pause(r.paused);
    }
}
pub fn stop(app: &mut App) {
    for t in &mut app.tabs {
        t.reading = None;
    }
}

/// The stretches of a page from a letter on. When a document is read to its end, what stands at the top or bottom of
/// every page is left out.
fn page_parts(r: &mut Reading, t: &PageText, start: usize) -> Vec<Part> {
    let end = r.last.filter(|l| l.0 == r.page).map_or(t.len(), |l| l.1.min(t.len()));
    let mut skip: Vec<Range<usize>> = vec![];
    if r.to_end {
        let mut now = vec![];
        let (first, last) = (0, t.blocks.len().saturating_sub(1));
        for i in [0, 1, last.saturating_sub(1), last] {
            let Some(b) = t.blocks.get(i).filter(|b| b.lines.len() == 1) else { continue };
            let c = t.lines[b.lines.start].chars.clone();
            let bare: String = t.chars[c.clone()].iter().map(|c| c.ch).filter(|c| c.is_alphabetic()).collect();
            // A number alone, or the title that stood there on the page before.
            let number = bare.is_empty() && (i == first || i == last);
            if number || r.edges.contains(&bare) {
                skip.push(c);
            }
            if !bare.is_empty() {
                now.push(bare);
            }
        }
        r.edges = now;
    }
    let v = t.flowing(start..end);
    parts(&v.into_iter().filter(|c| !skip.iter().any(|s| s.contains(&c.1))).collect::<Vec<_>>())
}

fn parts(v: &[(char, usize)]) -> Vec<Part> {
    let all: String = v.iter().map(|c| c.0).collect();
    let latin = tongue(&all);
    let mut out = vec![];
    let most = if voice::WORDS { 420 } else { 1 };
    let mut a = 0;
    for i in 0..=v.len() {
        let end = i == v.len() || v[i].0 == '\n';
        // Long paragraphs are given out by sentences.
        let sentence = !end && i > 0 && i - a > most && v[i].0 == ' ' && matches!(v[i - 1].0, '.' | '!' | '?' | '؟' | '。' | ';' | '…');
        if !(end || sentence) {
            continue;
        }
        let p = &v[a..i];
        a = i;
        if !p.iter().any(|c| c.0.is_alphanumeric()) {
            continue;
        }
        let text: String = p.iter().map(|c| c.0).collect();
        let from = p.iter().flat_map(|c| std::iter::repeat_n(c.1 as u32, c.0.len_utf16())).collect();
        out.push(Part { lang: by_script(&text).unwrap_or(latin), text, from });
    }
    out
}

/// Languages whose letters give them away.
fn by_script(t: &str) -> Option<&'static str> {
    let mut n: BTreeMap<&str, usize> = BTreeMap::new();
    let mut all = 0;
    for c in t.chars().filter(|c| c.is_alphabetic()) {
        all += 1;
        let l = match c as u32 {
            0x0590..=0x05ff => "he",
            0x0600..=0x06ff | 0x0750..=0x077f | 0xfb50..=0xfdff | 0xfe70..=0xfeff => "ar",
            0x0370..=0x03ff => "el",
            0x0400..=0x04ff => "ru",
            0x0900..=0x097f => "hi",
            0x0e00..=0x0e7f => "th",
            0x3040..=0x30ff => "ja",
            0x4e00..=0x9fff => "zh",
            0xac00..=0xd7af => "ko",
            _ => continue,
        };
        *n.entry(l).or_default() += 1;
    }
    if n.get("ja").is_some_and(|j| j * 8 > all) {
        return Some("ja");
    }
    let (l, k) = n.into_iter().max_by_key(|x| x.1)?;
    if l == "ar" && t.contains(['پ', 'چ', 'ژ', 'گ']) {
        return (k * 2 > all).then_some("fa");
    }
    (k * 2 > all).then_some(l)
}
/// Languages in Latin letters, by their smallest words.
fn tongue(t: &str) -> &'static str {
    const W: [(&str, &str); 9] = [
        ("en", " the and of to in is that for it with as was on are be this by "),
        ("de", " der die und das den von zu mit ist nicht ein eine auf für sich dem des im "),
        ("fr", " le la les et des est une un que pour dans qui sur pas du au avec ce "),
        ("es", " el la los las de que y en un una es por con para se del al no "),
        ("it", " il la di che e un una per non sono con del della le gli si nel "),
        ("pt", " o a os as de que e em um uma para com não por do da se no "),
        ("nl", " de het een en van is dat op te in met voor niet zijn die aan "),
        ("tr", " ve bir bu için ile da de olan olarak daha çok en ne gibi "),
        ("sv", " och att det som en på är av för med den till inte har ett "),
    ];
    let mut n = [0f32; 9];
    for w in t.split(|c: char| !c.is_alphabetic()).filter(|w| !w.is_empty()).take(1500) {
        let w = format!(" {} ", w.to_lowercase());
        for (i, l) in W.iter().enumerate() {
            if l.1.contains(&w) {
                n[i] += 1. / l.1.split(' ').count() as f32;
            }
        }
    }
    let i = (0..9).max_by(|a, b| n[*a].total_cmp(&n[*b])).unwrap_or(0);
    if n[i] > n[0] * 1.3 { W[i].0 } else { "en" }
}

/// Follow the voice. Called for every picture of the window.
pub fn watch(app: &mut App) {
    let App { tabs, s, .. } = app;
    let Some(t) = tabs.iter_mut().find(|t| t.reading.is_some()) else { return };
    let Some(mut r) = t.reading.take() else { return };
    let n = t.doc.page_count();
    if r.page >= n || t.rev(t.page_id(r.page)) != r.rev {
        // The page changed under the voice.
        return;
    }
    let (word, over) = r.voice.as_ref().map_or((None, true), |v| v.state());
    if let (Some(w), Some(p)) = (word, r.parts.get(r.at)) {
        r.word = span(p, w.start + r.skip..w.end + r.skip);
    }
    if over && !r.paused {
        (r.at, r.skip) = (r.at + 1, 0);
        while r.at >= r.parts.len() {
            r.page += 1;
            if r.page >= n || r.last.is_some_and(|l| r.page > l.0) {
                return;
            }
            let id = t.page_id(r.page);
            let x = t.text_now(&mut s.service, id).0;
            r.rev = t.rev(id);
            r.parts = page_parts(&mut r, &x, 0);
            r.at = 0;
        }
        r.say(&s.ctx);
    }
    // Keep the word in sight, unless people look somewhere else.
    if !r.word.is_empty() {
        let id = t.page_id(r.page);
        let q = t.text_now(&mut s.service, id).0.quads(r.word.clone());
        if let Some(b) = q.iter().flatten().map(|p| kurbo::Rect::from_points(*p, *p)).reduce(|a, b| a.union(b)) {
            let m = t.doc.page_matrix(id);
            let v = t.view();
            let there = v.at(r.page).is_some_and(|p| v.area.intersects(p.out_rect(b)));
            let moved = r.seen.is_some_and(|s| s != v.spot());
            if there {
                r.follow = true;
            } else if moved {
                r.follow = false;
            } else if r.follow {
                v.reveal(r.page, m.transform_rect_bbox(b));
            }
            r.seen = Some(v.spot());
        }
    }
    if !r.paused {
        s.ctx.request_repaint_after(std::time::Duration::from_millis(60));
    }
    t.reading = Some(r);
}

/// The line under the pages while something is read.
pub fn bar(ui: &mut Ui, app: &mut App) {
    let r = ui.max_rect();
    shade(ui.painter(), r, app.s.look.bar);
    hline(ui.painter(), r.x_range(), r.min.y, app.s.look.edge);
    let App { tabs, s, .. } = app;
    let Some(t) = tabs.iter_mut().find(|t| t.reading.is_some()) else { return };
    let label = t.page_name(t.reading.as_ref().map_or(0, |r| r.page));
    let Some(r) = &mut t.reading else { return };
    let (b, ctx) = (vec2(25., 23.), s.ctx.clone());
    let mut end = false;
    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 5.;
        ui.add_space(8.);
        if kit::label_button(ui, s, "speaker", if r.paused { "Go On" } else { "Pause" }, 23., false, true, false).clicked() {
            pause(r);
        }
        if kit::icon_button(ui, s, "left", b, false, r.at > 0).on_hover_text("Back one paragraph").clicked() {
            (r.at, r.skip) = (r.at - 1, 0);
            r.say(&ctx);
        }
        if kit::icon_button(ui, s, "right", b, false, r.at + 1 < r.parts.len()).on_hover_text("On to the next paragraph").clicked() {
            (r.at, r.skip) = (r.at + 1, 0);
            r.say(&ctx);
        }
        if kit::icon_button(ui, s, "x", b, false, true).on_hover_text("Stop reading").clicked() {
            end = true;
        }
        ui.add_space(6.);
        ui.label(format!("Reading page {label}"));
        ui.add_space(12.);
        ui.label("Speed");
        let name = |k: f32| format!("{}%", (k * 100.).round());
        let was = r.set.speed;
        kit::combo("speed").width(66.).selected_text(name(was)).show_ui(ui, |ui| {
            for k in [0.6, 0.8, 0.9, 1., 1.1, 1.25, 1.5, 1.75, 2., 2.5, 3.] {
                ui.selectable_value(&mut r.set.speed, k, name(k));
            }
        }).response.accessible_name("Speed");
        let lang = r.parts.get(r.at).map_or("en", |p| p.lang);
        let mine = voices().iter().filter(|v| v.speaks(lang)).collect::<Vec<_>>();
        let id = r.set.voices.get(lang).cloned().or_else(|| best(lang));
        let mut new = None;
        if !mine.is_empty() {
            ui.add_space(6.);
            ui.label("Voice");
            let now = mine.iter().find(|v| Some(&v.id) == id.as_ref()).map_or("The usual one", |v| &v.name);
            let all: Vec<String> = mine.iter().map(|v| format!("{}, {}", v.name, v.lang)).collect();
            let at = mine.iter().position(|v| Some(&v.id) == id.as_ref());
            if let Some(i) = kit::choose(ui, s, "Voice", 190., now, &all, at) {
                new = Some(mine[i].id.clone());
            }
        }
        if new.is_some() || was != r.set.speed {
            if let Some(v) = new {
                r.set.voices.insert(lang.into(), v);
            }
            platform::write_setting(FILE, &serde_json::to_vec(&r.set).unwrap_or_default());
            r.renew(&ctx);
        }
        if cfg!(target_os = "macos") && !mine.iter().any(|v| v.good > 1) {
            ui.weak("Better voices: System Settings, Accessibility, Spoken Content");
        }
    });
    if end {
        t.reading = None;
    }
}

pub struct Info {
    pub id: String,
    pub name: String,
    /// Such as `en-GB`.
    pub lang: String,
    pub good: u8,
}
impl Info {
    fn speaks(&self, lang: &str) -> bool {
        self.lang.split(['-', '_']).next().is_some_and(|l| l.eq_ignore_ascii_case(lang))
    }
}
/// All voices, asked for once, in a thread.
fn voices() -> &'static [Info] {
    static ALL: OnceLock<Vec<Info>> = OnceLock::new();
    if cfg!(target_arch = "wasm32") {
        // The browser hands them out late; an empty list is asked for again.
        if ALL.get().is_none() {
            let v = voice::list();
            if v.is_empty() {
                return &[];
            }
            let _ = ALL.set(v);
        }
        return ALL.get().map_or(&[], |v| v);
    }
    ALL.get_or_init(|| {
        let mut v = voice::list();
        v.sort_by(|a, b| b.good.cmp(&a.good).then_with(|| a.name.cmp(&b.name)));
        v
    })
}
/// The best voice for a language; `None` leaves it to the system.
fn best(lang: &str) -> Option<String> {
    let mut v = voices().iter().filter(|v| v.speaks(lang) && v.good > 1);
    // Among good ones, that of the country people have chosen for their computer.
    let first = v.next()?;
    let here = std::env::var("LANG").unwrap_or_default().replace('_', "-");
    Some(std::iter::once(first).chain(v).find(|v| v.good == first.good && here.starts_with(&v.lang)).unwrap_or(first).id.clone())
}

#[cfg(target_os = "macos")]
mod voice {
    use super::Info;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol};
    use objc2::{AllocAnyThread, DefinedClass, class, define_class, msg_send};
    use objc2_foundation::{NSArray, NSRange, NSString};
    use std::ops::Range;
    use std::sync::{Arc, Mutex};

    #[link(name = "AVFoundation", kind = "framework")]
    unsafe extern "C" {}

    pub const WORDS: bool = true;
    type Said = Arc<Mutex<(Option<Range<usize>>, bool)>>;

    pub struct Ivars {
        said: Said,
        ctx: egui::Context,
    }
    define_class!(
        // Safe: a plain object without demands on its class, whose methods only touch what is shared safely.
        #[unsafe(super(NSObject))]
        #[name = "PapermothEar"]
        #[ivars = Ivars]
        pub struct Ear;

        impl Ear {
            #[unsafe(method(speechSynthesizer:willSpeakRangeOfSpeechString:utterance:))]
            fn word(&self, _s: &AnyObject, r: NSRange, _u: &AnyObject) {
                self.tell(|s| s.0 = Some(r.location..r.location + r.length));
            }
            #[unsafe(method(speechSynthesizer:didFinishSpeechUtterance:))]
            fn finished(&self, _s: &AnyObject, _u: &AnyObject) {
                self.tell(|s| s.1 = true);
            }
        }
        unsafe impl NSObjectProtocol for Ear {}
    );
    impl Ear {
        fn new(said: Said, ctx: egui::Context) -> Retained<Self> {
            let this = Self::alloc().set_ivars(Ivars { said, ctx });
            unsafe { msg_send![super(this), init] }
        }
        fn tell(&self, f: impl FnOnce(&mut (Option<Range<usize>>, bool))) {
            f(&mut self.ivars().said.lock().unwrap_or_else(|e| e.into_inner()));
            self.ivars().ctx.request_repaint();
        }
    }

    pub fn here() -> bool {
        true
    }
    pub fn list() -> Vec<Info> {
        unsafe {
            let v: Retained<NSArray<AnyObject>> = msg_send![class!(AVSpeechSynthesisVoice), speechVoices];
            v.iter()
                .filter_map(|v| {
                    let id: Retained<NSString> = msg_send![&*v, identifier];
                    let name: Retained<NSString> = msg_send![&*v, name];
                    let lang: Retained<NSString> = msg_send![&*v, language];
                    let good: isize = msg_send![&*v, quality];
                    let id = id.to_string();
                    // Joke voices such as bells and robots, and the old ones that sound like them.
                    if id.contains("speech.synthesis.voice") || id.contains("eloquence") {
                        return None;
                    }
                    Some(Info { id, name: name.to_string(), lang: lang.to_string(), good: good.clamp(0, 3) as u8 })
                })
                .collect()
        }
    }

    pub struct Voice {
        synth: Retained<AnyObject>,
        _ear: Retained<Ear>,
        said: Said,
    }
    impl Voice {
        pub fn say(ctx: &egui::Context, text: &str, lang: &str, id: Option<&str>, speed: f32) -> Option<Self> {
            let said: Said = Default::default();
            let ear = Ear::new(said.clone(), ctx.clone());
            // A fresh one each time: one that was stopped a moment ago may swallow what comes next.
            let synth: Retained<AnyObject> = unsafe { msg_send![class!(AVSpeechSynthesizer), new] };
            unsafe {
                let u: Retained<AnyObject> = msg_send![class!(AVSpeechUtterance), speechUtteranceWithString: &*NSString::from_str(text)];
                let v: Option<Retained<AnyObject>> = match id {
                    Some(i) => msg_send![class!(AVSpeechSynthesisVoice), voiceWithIdentifier: &*NSString::from_str(i)],
                    None => {
                        let v: Option<Retained<AnyObject>> = msg_send![class!(AVSpeechSynthesisVoice), voiceWithLanguage: std::ptr::null::<NSString>()];
                        let same = v.as_ref().is_some_and(|v| {
                            let l: Retained<NSString> = msg_send![&**v, language];
                            l.to_string().starts_with(lang)
                        });
                        if same { v } else { msg_send![class!(AVSpeechSynthesisVoice), voiceWithLanguage: &*NSString::from_str(lang)] }
                    }
                };
                if let Some(v) = v {
                    let _: () = msg_send![&*u, setVoice: &*v];
                }
                // Half is the usual speed; above it, the scale is steeper.
                let rate = if speed <= 1. { 0.5 * speed } else { (0.5 + (speed - 1.) * 0.14).min(1.) };
                let _: () = msg_send![&*u, setRate: rate];
                if std::env::var_os("PAPERMOTH_QUIET").is_some() {
                    let _: () = msg_send![&*u, setVolume: 0f32];
                }
                let _: () = msg_send![&*synth, setDelegate: &*ear];
                let _: () = msg_send![&*synth, speakUtterance: &*u];
            }
            Some(Self { synth, _ear: ear, said })
        }
        pub fn state(&self) -> (Option<Range<usize>>, bool) {
            self.said.lock().unwrap_or_else(|e| e.into_inner()).clone()
        }
        pub fn pause(&mut self, on: bool) {
            let _: bool = unsafe { if on { msg_send![&*self.synth, pauseSpeakingAtBoundary: 0isize] } else { msg_send![&*self.synth, continueSpeaking] } };
        }
    }
    impl Drop for Voice {
        fn drop(&mut self) {
            let _: bool = unsafe { msg_send![&*self.synth, stopSpeakingAtBoundary: 0isize] };
        }
    }
}

#[cfg(windows)]
mod voice {
    use super::Info;
    use std::ops::Range;
    use windows::Win32::Globalization::LCIDToLocaleName;
    use windows::Win32::Media::Speech::*;
    use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree};
    use windows::core::{HSTRING, PCWSTR, PWSTR, Result, w};

    pub const WORDS: bool = true;
    pub struct Voice {
        v: ISpVoice,
        begun: std::time::Instant,
    }
    fn string(p: PWSTR) -> String {
        unsafe {
            let t = p.to_string().unwrap_or_default();
            CoTaskMemFree(Some(p.0 as *const _));
            t
        }
    }
    pub fn here() -> bool {
        true
    }
    pub fn list() -> Vec<Info> {
        let mut out: Vec<Info> = vec![];
        for place in ["Speech_OneCore", "Speech"] {
            let _ = take(place, &mut out);
        }
        out
    }
    fn take(place: &str, out: &mut Vec<Info>) -> Result<()> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let c: ISpObjectTokenCategory = CoCreateInstance(&SpObjectTokenCategory, None, CLSCTX_ALL)?;
            c.SetId(&HSTRING::from(format!("HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\{place}\\Voices")), false)?;
            let all = c.EnumTokens(PCWSTR::null(), PCWSTR::null())?;
            let mut n = 0;
            all.GetCount(&mut n)?;
            for i in 0..n {
                let t = all.Item(i)?;
                let id = string(t.GetId()?);
                let name = string(t.GetStringValue(PCWSTR::null())?);
                let a = t.OpenKey(w!("Attributes"))?;
                let l = string(a.GetStringValue(w!("Language"))?);
                let code = u32::from_str_radix(l.split(';').next().unwrap_or(""), 16).unwrap_or(0x409);
                let mut b = [0u16; 86];
                let k = LCIDToLocaleName(code, Some(&mut b), 0).max(1) as usize;
                let lang = String::from_utf16_lossy(&b[..k - 1]);
                let name = name.split(" - ").next().unwrap_or(&name).replace("Microsoft ", "");
                if !out.iter().any(|v| v.name == name || v.name.starts_with(name.trim_end_matches(" Desktop"))) {
                    out.push(Info { id, name, lang, good: if place == "Speech_OneCore" { 2 } else { 1 } });
                }
            }
        }
        Ok(())
    }
    impl Voice {
        pub fn say(_: &egui::Context, text: &str, lang: &str, id: Option<&str>, speed: f32) -> Option<Self> {
            let f = || -> Result<ISpVoice> {
                unsafe {
                    let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
                    let v: ISpVoice = CoCreateInstance(&SpVoice, None, CLSCTX_ALL)?;
                    let any = super::voices().iter().find(|v| v.speaks(lang)).map(|v| v.id.as_str());
                    if let Some(id) = id.or(any) {
                        let t: ISpObjectToken = CoCreateInstance(&SpObjectToken, None, CLSCTX_ALL)?;
                        if t.SetId(PCWSTR::null(), &HSTRING::from(id), false).is_ok() {
                            let _ = v.SetVoice(&t);
                        }
                    }
                    // Ten steps make it three times as fast.
                    let _ = v.SetRate((speed.max(0.3).log(3.) * 10.).round().clamp(-10., 10.) as i32);
                    v.Speak(&HSTRING::from(text), (SPF_ASYNC.0 | SPF_IS_NOT_XML.0) as u32, None)?;
                    Ok(v)
                }
            };
            Some(Self { v: f().ok()?, begun: std::time::Instant::now() })
        }
        pub fn state(&self) -> (Option<Range<usize>>, bool) {
            let mut s = SPVOICESTATUS::default();
            if unsafe { self.v.GetStatus(&mut s, std::ptr::null_mut()) }.is_err() {
                return (None, true);
            }
            let w = s.ulInputWordPos as usize;
            let over = s.dwRunningState & SPRS_DONE.0 as u32 != 0 && self.begun.elapsed().as_millis() > 150;
            ((s.ulInputWordLen > 0).then(|| w..w + s.ulInputWordLen as usize), over)
        }
        pub fn pause(&mut self, on: bool) {
            let _ = unsafe { if on { self.v.Pause() } else { self.v.Resume() } };
        }
    }
    impl Drop for Voice {
        fn drop(&mut self) {
            unsafe {
                let _ = self.v.Resume();
                let _ = self.v.Speak(PCWSTR::null(), SPF_PURGEBEFORESPEAK.0 as u32, None);
            }
        }
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
mod voice {
    use super::Info;
    use std::ops::Range;
    use std::process::{Child, Command, Stdio};
    use std::sync::Mutex;

    /// These programs do not tell where they are, so whole sentences are lit.
    pub const WORDS: bool = false;
    pub struct Voice {
        child: Mutex<Child>,
        how: (String, String, f32),
        paused: bool,
    }
    fn program() -> Option<&'static str> {
        static P: std::sync::OnceLock<Option<&'static str>> = std::sync::OnceLock::new();
        *P.get_or_init(|| ["spd-say", "espeak-ng", "espeak"].into_iter().find(|p| Command::new(p).arg("--version").stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok()))
    }
    pub fn here() -> bool {
        program().is_some()
    }
    pub fn list() -> Vec<Info> {
        vec![]
    }
    fn start(text: &str, lang: &str, speed: f32) -> Option<Child> {
        let p = program()?;
        let mut c = Command::new(p);
        if p == "spd-say" {
            c.args(["--wait", "-l", lang, "-r", &format!("{}", (speed.max(0.3).log(3.) * 100.).round().clamp(-100., 100.))]);
        } else {
            c.args(["-v", lang, "-s", &format!("{}", (175. * speed).round())]);
        }
        c.arg("--").arg(text).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().ok()
    }
    impl Voice {
        pub fn say(_: &egui::Context, text: &str, lang: &str, _: Option<&str>, speed: f32) -> Option<Self> {
            Some(Self { child: Mutex::new(start(text, lang, speed)?), how: (text.into(), lang.into(), speed), paused: false })
        }
        pub fn state(&self) -> (Option<Range<usize>>, bool) {
            let over = !self.paused && !matches!(self.child.lock().unwrap_or_else(|e| e.into_inner()).try_wait(), Ok(None));
            (None, over)
        }
        pub fn pause(&mut self, on: bool) {
            if on {
                self.quiet();
            } else if let Some(c) = start(&self.how.0, &self.how.1, self.how.2) {
                self.child = Mutex::new(c);
            }
            self.paused = on;
        }
        fn quiet(&self) {
            if program() == Some("spd-say") {
                let _ = Command::new("spd-say").arg("--cancel").status();
            }
            let mut c = self.child.lock().unwrap_or_else(|e| e.into_inner());
            let _ = c.kill();
            let _ = c.wait();
        }
    }
    impl Drop for Voice {
        fn drop(&mut self) {
            if !self.state().1 {
                self.quiet();
            }
        }
    }
}

#[cfg(target_arch = "wasm32")]
mod voice {
    use super::Info;
    use std::cell::RefCell;
    use std::ops::Range;
    use std::rc::Rc;
    use wasm_bindgen::JsCast;
    use wasm_bindgen::closure::Closure;
    use web_sys::{SpeechSynthesis, SpeechSynthesisEvent, SpeechSynthesisUtterance, SpeechSynthesisVoice};

    pub const WORDS: bool = true;
    type Said = Rc<RefCell<(Option<Range<usize>>, bool)>>;
    type Heard = Closure<dyn FnMut(SpeechSynthesisEvent)>;
    pub struct Voice {
        said: Said,
        u: SpeechSynthesisUtterance,
        _keep: [Heard; 2],
    }
    fn all() -> Option<SpeechSynthesis> {
        web_sys::window()?.speech_synthesis().ok()
    }
    fn each() -> Vec<SpeechSynthesisVoice> {
        all().map_or(vec![], |s| s.get_voices().iter().filter_map(|v| v.dyn_into().ok()).collect())
    }
    pub fn here() -> bool {
        all().is_some()
    }
    pub fn list() -> Vec<Info> {
        each().iter().map(|v| Info { id: v.voice_uri(), name: v.name(), lang: v.lang(), good: if v.name().contains("Natural") || v.name().contains("Premium") { 2 } else { 1 } }).collect()
    }
    impl Voice {
        pub fn say(ctx: &egui::Context, text: &str, lang: &str, id: Option<&str>, speed: f32) -> Option<Self> {
            let s = all()?;
            s.cancel();
            let u = SpeechSynthesisUtterance::new_with_text(text).ok()?;
            u.set_rate(speed);
            u.set_lang(lang);
            if let Some(v) = id.and_then(|i| each().into_iter().find(|v| v.voice_uri() == i)) {
                u.set_voice(Some(&v));
            }
            let said: Said = Default::default();
            let (a, c) = (said.clone(), ctx.clone());
            let text: Vec<u16> = text.encode_utf16().collect();
            let word = Heard::new(move |e: SpeechSynthesisEvent| {
                let from = e.char_index() as usize;
                let len = e.char_length().map(|n| n as usize).filter(|n| *n > 0).unwrap_or_else(|| text.iter().skip(from).take_while(|c| **c != 32).count());
                a.borrow_mut().0 = Some(from..from + len);
                c.request_repaint();
            });
            let (b, c) = (said.clone(), ctx.clone());
            let end = Heard::new(move |_: SpeechSynthesisEvent| {
                b.borrow_mut().1 = true;
                c.request_repaint();
            });
            u.set_onboundary(Some(word.as_ref().unchecked_ref()));
            u.set_onend(Some(end.as_ref().unchecked_ref()));
            s.speak(&u);
            Some(Self { said, u, _keep: [word, end] })
        }
        pub fn state(&self) -> (Option<Range<usize>>, bool) {
            self.said.borrow().clone()
        }
        pub fn pause(&mut self, on: bool) {
            if let Some(s) = all() {
                if on { s.pause() } else { s.resume() }
            }
        }
    }
    impl Drop for Voice {
        fn drop(&mut self) {
            self.u.set_onend(None);
            self.u.set_onboundary(None);
            if let Some(s) = all() {
                s.cancel();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_voice_gets() {
        let s = "The house by the sea is for rent.\n12\nالبيت على البحر للإيجار\n";
        let v: Vec<(char, usize)> = s.chars().enumerate().map(|(i, c)| (c, i)).collect();
        let p = parts(&v);
        assert_eq!(p.len(), 3);
        assert_eq!((p[0].lang, p[1].text.trim(), p[2].lang), ("en", "12", "ar"));
        // "house" is letters 4 to 9, also in the units of the voice.
        assert_eq!(span(&p[0], 4..9), 4..9);
        // Letters outside the basic plane count double.
        let v: Vec<(char, usize)> = "𝒜b cd".chars().enumerate().map(|(i, c)| (c, i)).collect();
        assert_eq!(span(&parts(&v)[0], 4..6), 3..5);
        assert_eq!(tongue("Der Vertrag ist nicht von dem Mieter und der Frau unterschrieben, die im Haus wohnt."), "de");
        assert_eq!(tongue("Le contrat est signé par le locataire et la dame qui habite dans la maison."), "fr");
        assert_eq!(tongue("CV 2026"), "en");
        assert_eq!((by_script("これは本です"), by_script("这是一本书"), by_script("گزارش کار")), (Some("ja"), Some("zh"), Some("fa")));
        // A long paragraph is given out in pieces, and nothing is lost.
        let s = "One sentence follows the other here. ".repeat(40);
        let v: Vec<(char, usize)> = s.chars().enumerate().map(|(i, c)| (c, i)).collect();
        let p = parts(&v);
        assert!(p.len() > 2 && p.iter().map(|p| p.text.len()).sum::<usize>() >= s.trim_end().len(), "{}", p.len());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn this_computer_has_voices() {
        let v = voices();
        assert!(v.iter().any(|v| v.speaks("en")), "{}", v.len());
        assert!(v.iter().all(|v| !v.name.is_empty() && !v.id.is_empty()));
    }
}
