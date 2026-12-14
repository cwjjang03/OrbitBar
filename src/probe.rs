use crate::{dock, metrics, net, shell, store};
use anyhow::{ensure, Result};
use serde_json::json;
use std::{path::Path, time::Duration};
pub fn check(report: &Path) -> Result<()> {
    let d = tempfile::tempdir()?;
    let dir = d.path();
    store::migrate(dir)?;
    let pins: Vec<dock::Pin> = store::get(dir.join("dock-pins.json")).unwrap_or_default();
    let order: Vec<String> = store::get(dir.join("order.json")).unwrap_or_default();
    let sampler = metrics::start();
    let (tx, rx) = net::start(dir.to_owned());
    shell::init();
    let audio = shell::audio(None, false).is_ok();
    let (g, _) = dock::collect(&pins, &order, &mut Default::default(), Default::default());
    let mut lists = 0;
    for app in g.iter().filter(|g| g.pinned) {
        if !shell::jumps(app).is_empty() {
            lists += 1
        }
    }
    let sample = sampler.recv_timeout(Duration::from_secs(10))?;
    let mut n = rx.recv_timeout(Duration::from_secs(3))?;
    for _ in 0..3 {
        if n.at > 0 {
            break;
        }
        n = rx.recv_timeout(Duration::from_secs(3))?
    }
    let normal = !n.precise(crate::now());
    let mut precise = false;
    let mut restored = false;
    if normal {
        tx.send(true)?;
        for _ in 0..3 {
            if rx
                .recv_timeout(Duration::from_secs(3))?
                .precise(crate::now())
            {
                precise = true;
                break;
            }
        }
        tx.send(false)?;
        for _ in 0..3 {
            if !rx
                .recv_timeout(Duration::from_secs(3))?
                .precise(crate::now())
            {
                restored = true;
                break;
            }
        }
    }

    let data = json!({"audio":audio,"pins":pins.len(),"order":order.len(),"groups":g.len(),"jumpLists":lists,"sensors":sample.values.map(|v|v.is_some()),"network":n.status(n.at).0,"pingTarget":net::TARGET,"pingMs":n.latency(n.at),"probes":n.probes,"events":n.events.len(),"precise":precise,"restored":restored,"import":store::get::<serde_json::Value>(dir.join("import.json"))});
    store::save(report, &data)?;
    ensure!(n.at > 0 && sample.values[0].is_some() && g.len() >= pins.len());
    Ok(())
}

pub fn renders(dir: &Path, out: &Path) -> Result<()> {
    use crate::{paint::*, ui::*};
    std::fs::create_dir_all(out)?;
    let mut m = Model::load(dir);
    let fonts = Fonts::new();
    m.refresh(dir, Default::default());
    m.audio = shell::audio(None, false).unwrap_or_default();
    let rx = metrics::start();
    m.data
        .push(rx.recv_timeout(Duration::from_secs(6))?, &m.rules);
    let (_, net) = net::start(dir.to_owned());
    for _ in 0..3 {
        m.network = net.recv_timeout(Duration::from_secs(4))?;
        if m.network.at > 0 {
            break;
        }
    }
    m.cal_state = "일정 비공개 · 화면 검사".into();
    for (name, w, h) in [("top", 2048, TOP_HEIGHT), ("dock", m.dock_w(2048), 82)] {
        let mut f = Frame::new(&fonts, w, h, 1.25, (-100, -100));
        if name == "top" {
            m.top(&mut f)
        } else {
            m.dock(&mut f, 0., None)
        }
        f.c.pix.save_png(out.join(format!("{name}.png")))?;
    }
    for p in [
        Panel::Calendar,
        Panel::Audio,
        Panel::System,
        Panel::Metrics,
        Panel::Tray,
        Panel::Menu,
        Panel::Network,
    ] {
        m.panel = p;
        let (w, h) = m.size(2048, 1152);
        let mut f = Frame::new(&fonts, w, h, 1.25, (-100, -100));
        m.popup(&mut f);
        ensure!(f
            .hits
            .iter()
            .all(|(b, _)| b.x >= 0 && b.y >= 0 && b.x + b.w <= w && b.y + b.h <= h));
        f.c.pix.save_png(out.join(format!("{p:?}.png")))?;
    }
    Ok(())
}
