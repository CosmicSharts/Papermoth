//! Drives the window without showing it, for tests and pictures.
//!
//! Every argument is a step: open=FILE cmd=NAME size=WxH scale=N click=x,y dclick= tclick= rclick=
//! shift-click= cmd-click= alt-click= drag=x,y,x,y[,x,y…] move=x,y on=WORDS ron=WORDS choose=WORDS
//! wheel=x,y,dy pinch=x,y,k type=TEXT key=cmd+z copy cut paste=TEXT press=LABEL drop=FILE@x,y
//! answer=PATH (for the next question for a file) wait=FRAMES ready state names times done
//! shot=FILE. As the first argument icons=DIR writes the icon of the program.

use egui::{Event, Modifiers, PointerButton, pos2, vec2};
use papermoth_app::platform::Picked;
#[path = "../tests/drive/mod.rs"]
mod drive;
use drive::Drive;

fn nums(v: &str) -> Vec<f32> {
    v.split([',', 'x']).map(|n| n.trim().parse().unwrap_or_else(|_| panic!("not a number in {v}"))).collect()
}

fn main() {
    let steps: Vec<String> = std::env::args().skip(1).collect();
    // For packaging: the program's icon in all sizes.
    if let Some(dir) = steps.first().and_then(|s| s.strip_prefix("icons=")) {
        std::fs::create_dir_all(dir).expect("a folder");
        for n in [16u16, 24, 32, 48, 64, 128, 256, 512, 1024] {
            image::save_buffer(format!("{dir}/{n}.png"), &papermoth_app::icons::app_icon(n), n.into(), n.into(), image::ColorType::Rgba8).expect("saved");
        }
        return;
    }
    let get = |n: &str| steps.iter().find_map(|s| s.strip_prefix(n));
    let size = get("size=").map_or(vec![1180., 860.], nums);
    let scale = get("scale=").map_or(1., |s| s.parse().unwrap());
    if std::env::var_os("PAPERMOTH_HOME").is_none() {
        panic!("set PAPERMOTH_HOME so that the real settings are left alone");
    }
    let mut d = Drive::new([size[0], size[1]], scale, true);
    for s in &steps {
        let (n, v) = s.split_once('=').unwrap_or((s, ""));
        match n {
            "size" | "scale" => {}
            "open" => d.open(vec![Picked::file(v.into())]),
            "answer" => d.answer(v),
            "cmd" => d.command(v),
            "click" | "dclick" | "tclick" | "rclick" | "shift-click" | "cmd-click" | "alt-click" => {
                let p = nums(v);
                let (b, k, m) = match n {
                    "dclick" => (PointerButton::Primary, 2, Modifiers::NONE),
                    "tclick" => (PointerButton::Primary, 3, Modifiers::NONE),
                    "rclick" => (PointerButton::Secondary, 1, Modifiers::NONE),
                    "shift-click" => (PointerButton::Primary, 1, Modifiers::SHIFT),
                    "cmd-click" => (PointerButton::Primary, 1, Modifiers::COMMAND | Modifiers::MAC_CMD),
                    "alt-click" => (PointerButton::Primary, 1, Modifiers::ALT),
                    _ => (PointerButton::Primary, 1, Modifiers::NONE),
                };
                d.click_with(pos2(p[0], p[1]), b, k, m);
            }
            "move" => {
                let p = nums(v);
                d.point(pos2(p[0], p[1]));
            }
            "drag" => {
                let p = nums(v);
                d.drag(&p.chunks(2).map(|c| pos2(c[0], c[1])).collect::<Vec<_>>());
            }
            // The same with words on the page.
            "on" => {
                let c = d.place(v).center();
                d.click(c);
            }
            "ron" => {
                let c = d.place(v).center();
                d.click_with(c, PointerButton::Secondary, 1, Modifiers::NONE);
            }
            "choose" => d.choose(v),
            "wheel" => {
                let p = nums(v);
                d.wheel(pos2(p[0], p[1]), vec2(0., p[2]), Modifiers::NONE);
            }
            "pinch" => {
                let p = nums(v);
                d.h.event(Event::PointerMoved(pos2(p[0], p[1])));
                d.step();
                d.h.event(Event::Zoom(p[2]));
                d.steps(12);
            }
            "type" => d.text(v),
            "key" => d.key(v),
            "copy" => d.event(Event::Copy),
            "cut" => d.event(Event::Cut),
            "paste" => d.event(Event::Paste(v.into())),
            "press" => {
                if !d.press(v) {
                    println!("NOT FOUND: {v}");
                }
            }
            "drop" => {
                let (f, at) = v.split_once('@').unwrap_or((v, "600,400"));
                let p = nums(at);
                d.h.event(Event::PointerMoved(pos2(p[0], p[1])));
                d.step();
                d.app().let_fall(vec![Picked::file(f.into())]);
                d.steps(3);
                d.ready();
            }
            "wait" => d.steps(v.parse().unwrap()),
            "ready" => d.ready(),
            "times" => {
                let mut t = std::mem::take(&mut d.times);
                t.sort_by(f32::total_cmp);
                let n = t.len().max(1);
                println!("{} frames: middle {:.1} ms, 95% {:.1} ms, longest {:.1} ms", n, t[n / 2], t[n * 95 / 100], t[n - 1]);
            }
            "state" => println!("{}", d.state()),
            "done" => println!("{:#?}", d.done()),
            "names" => {
                d.h.run_steps(1);
                println!("without a name: {:#?}", d.h.unnamed_widgets());
            }
            "shot" => {
                let img = d.h.render().expect("a picture");
                img.save(v).expect("saved");
                println!("{v} {}x{}", img.width(), img.height());
            }
            _ => panic!("no step {n}"),
        }
    }
}
