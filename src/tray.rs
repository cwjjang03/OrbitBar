use crate::paint::{rgba, IconImage};
use serde::{Deserialize, Serialize};
use std::{sync::mpsc, thread};
pub use systray_util::SystrayIconAction as Action;
use systray_util::*;

pub struct Icon {
    pub id: String,
    pub key: String,
    pub name: String,
    pub icon: IconImage,
    pub gray: IconImage,
}
impl Icon {
    fn new(i: SystrayIcon) -> Option<Self> {
        if !i.is_visible {
            return None;
        }
        let image = i.icon_image?;
        let (w, h) = (image.width(), image.height());
        let id = i.stable_id.to_string();
        let name = i
            .tooltip
            .lines()
            .find(|s| !s.trim().is_empty())
            .unwrap_or("")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let uid = id.split_once(':').map(|x| x.1).unwrap_or("");
        let key = if !id.contains(':') {
            format!("guid:{id}")
        } else if !name.is_empty() {
            format!("name:{}", serde_json::json!([uid, name.to_lowercase()]))
        } else if let Some(hash) = i.icon_image_hash {
            format!("image:{}", serde_json::json!([uid, hash]))
        } else {
            format!("session:{id}")
        };
        Some(Self {
            id,
            key,
            name: if name.is_empty() {
                "트레이 앱".into()
            } else {
                name
            },
            icon: rgba(image.as_raw(), w, h, false)?.into(),
            gray: rgba(image.as_raw(), w, h, true)?.into(),
        })
    }
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Prefs {
    pub visible_limit: usize,
    pub pinned: Vec<String>,
    pub hidden: Vec<String>,
    pub order: Vec<String>,
}
impl Default for Prefs {
    fn default() -> Self {
        Self {
            visible_limit: 5,
            pinned: vec![],
            hidden: vec![],
            order: vec![],
        }
    }
}
impl Prefs {
    pub fn mode(&self, key: &String) -> i32 {
        if self.hidden.contains(key) {
            2
        } else if self.pinned.contains(key) {
            0
        } else {
            1
        }
    }
    pub fn sort(&self, items: &mut [Icon]) {
        items.sort_by_key(|i| {
            (
                self.mode(&i.key),
                self.order
                    .iter()
                    .position(|k| *k == i.key)
                    .unwrap_or(usize::MAX),
            )
        })
    }
    pub fn change(&mut self, items: &[Icon], key: String, cmd: i32) {
        let mode = self.mode(&key);
        if cmd <= 1 {
            self.pinned.retain(|k| k != &key);
            self.hidden.retain(|k| k != &key);
            if cmd == 0 && mode != 0 {
                self.pinned.push(key)
            } else if cmd == 1 && mode != 2 {
                self.hidden.push(key)
            }
        } else {
            let mut order = vec![];
            for item in items {
                if !order.contains(&item.key) {
                    order.push(item.key.clone())
                }
            }
            if let Some(i) = order.iter().position(|k| k == &key) {
                let j = if cmd == 2 { i.saturating_sub(1) } else { i + 1 };
                if j < order.len() && self.mode(&order[j]) == mode {
                    order.swap(i, j)
                }
            }
            for k in &self.order {
                if !order.contains(k) {
                    order.push(k.clone())
                }
            }
            self.order = order;
        }
    }
}
pub type Sender = tokio::sync::mpsc::UnboundedSender<(String, Action)>;
pub fn start() -> (Sender, mpsc::Receiver<Vec<Icon>>) {
    let (tx, rx) = mpsc::channel();
    let (send, mut act) = tokio::sync::mpsc::unbounded_channel::<(String, Action)>();
    thread::spawn(move || {
        let Ok(mut tray) = Systray::new() else { return };
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        rt.block_on(async move{
 let mut dirty=true;let mut interval=tokio::time::interval(std::time::Duration::from_millis(150));
 loop{tokio::select!{
 e=tray.events()=>{if e.is_none(){break}dirty=true;},
 a=act.recv()=>{let Some((key,action))=a else{break};if let Ok(id)=key.parse(){let _=tray.send_action(&id,&action);}},
 _=interval.tick()=>{if dirty{let mut v:Vec<_>=tray.icons().into_iter().filter_map(Icon::new).collect();v.sort_by(|a,b|a.name.cmp(&b.name));if tx.send(v).is_err(){break}dirty=false;}}
 }}
 });
    });
    (send, rx)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn priority() {
        let mut p = Prefs::default();
        p.change(&[], "a".into(), 0);
        assert_eq!(p.mode(&"a".into()), 0);
        p.change(&[], "a".into(), 1);
        assert!(p.pinned.is_empty());
        assert_eq!(p.mode(&"a".into()), 2);
    }
}
