use crate::state::BackendEvent;
use mdns_sd::{ServiceDaemon, ServiceEvent};
use std::collections::HashMap;
use std::thread;
use tokio::sync::mpsc;

pub const MDNS_SERVICE_TYPE: &str = "_camcraft._tcp.local.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WifiDevice {
    pub fullname: String,
    pub name: String,
    pub host: String,
    pub port: u16,
}

/// Inicia un hilo ligero en segundo plano que descubre teléfonos CamCraft anunciados
/// por mDNS (`_camcraft._tcp.local.`) en la red Wi-Fi local.
pub fn spawn_mdns_browser(
    evt_tx: mpsc::UnboundedSender<BackendEvent>,
    egui_ctx: egui::Context,
) {
    thread::Builder::new()
        .name("camcraft-mdns".to_string())
        .spawn(move || {
            let Ok(daemon) = ServiceDaemon::new() else {
                return;
            };
            let Ok(receiver) = daemon.browse(MDNS_SERVICE_TYPE) else {
                return;
            };

            let mut discovered: HashMap<String, WifiDevice> = HashMap::new();

            while let Ok(event) = receiver.recv() {
                let mut changed = false;
                match event {
                    ServiceEvent::ServiceResolved(info) => {
                        let ipv4 = info.get_addresses_v4().into_iter().next();
                        if let Some(ip) = ipv4 {
                            let fullname = info.get_fullname().to_string();
                            let friendly = fullname
                                .split('.')
                                .next()
                                .unwrap_or(&fullname)
                                .to_string();
                            let dev = WifiDevice {
                                fullname: fullname.clone(),
                                name: friendly,
                                host: ip.to_string(),
                                port: info.get_port(),
                            };
                            if discovered.get(&fullname) != Some(&dev) {
                                discovered.insert(fullname, dev);
                                changed = true;
                            }
                        }
                    }
                    ServiceEvent::ServiceRemoved(_, fullname) => {
                        if discovered.remove(&fullname).is_some() {
                            changed = true;
                        }
                    }
                    _ => {}
                }

                if changed {
                    let mut list: Vec<WifiDevice> = discovered.values().cloned().collect();
                    list.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.host.cmp(&b.host)));
                    if evt_tx.send(BackendEvent::WifiDevicesUpdated(list)).is_err() {
                        break;
                    }
                    egui_ctx.request_repaint();
                }
            }

            let _ = daemon.shutdown();
        })
        .ok();
}
