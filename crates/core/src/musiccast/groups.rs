use super::api::ApiError;
use super::hub::{text, Hub};
use serde_json::{json, Value};

const NO_GROUP: &str = "00000000000000000000000000000000";

impl Hub {
    /// Make `rooms` (receiver id, zone) play whatever `leader` is playing.
    /// Rooms already linked but not listed are released.
    pub async fn link(
        &self,
        leader: &str,
        leader_zone: &str,
        rooms: &[(String, String)],
    ) -> Result<(), ApiError> {
        let info = self.get(leader, "dist/getDistributionInfo", &[]).await?;
        let server = self.device(leader)?;
        let current: Vec<String> = info["client_list"]
            .as_array()
            .map(|list| list.iter().map(|c| text(&c["ip_address"])).collect())
            .unwrap_or_default();

        // A receiver joins once, with the list of its zones that should play.
        let mut wanted: Vec<(String, Vec<String>)> = Vec::new();
        for (id, zone) in rooms.iter().filter(|(id, _)| id != leader) {
            match wanted.iter_mut().find(|(known, _)| known == id) {
                Some((_, zones)) => zones.push(zone.clone()),
                None => wanted.push((id.clone(), vec![zone.clone()])),
            }
        }
        let mut addresses = Vec::new();
        for (id, _) in &wanted {
            addresses.push(self.device(id)?.address().to_string());
        }

        let leaving: Vec<String> = current.iter().filter(|a| !addresses.contains(a)).cloned().collect();
        if !leaving.is_empty() {
            self.post(leader, "dist/setServerInfo", json!({
                "group_id": info["group_id"], "type": "remove", "client_list": leaving,
            }))
            .await?;
            for address in &leaving {
                if let Some(device) = self.find_by_address(address) {
                    // It may be switched off; the server already let it go.
                    let _ = self.post(&device.id, "dist/setClientInfo", json!({"group_id": ""})).await;
                }
            }
        }
        if wanted.is_empty() {
            self.post(leader, "dist/setServerInfo", json!({"group_id": ""})).await?;
            return Ok(());
        }

        let existing = text(&info["group_id"]);
        let leads = info["role"] == "server" && existing != NO_GROUP && !existing.is_empty();
        let group = if leads { existing } else { new_group_id() };
        for (id, zones) in &wanted {
            self.post(id, "dist/setClientInfo", json!({
                "group_id": group, "zone": zones, "server_ip_address": server.address().to_string(),
            }))
            .await?;
        }
        self.post(leader, "dist/setServerInfo", json!({
            "group_id": group, "zone": leader_zone, "type": "add", "client_list": addresses,
        }))
        .await?;
        self.get(leader, "dist/startDistribution", &[("num", "0")]).await?;
        Ok(())
    }

    /// Take one receiver out of whatever group it is in.
    pub async fn unlink(&self, id: &str) -> Result<(), ApiError> {
        let info = self.get(id, "dist/getDistributionInfo", &[]).await?;
        if info["role"] == "server" {
            return self.link(id, info["server_zone"].as_str().unwrap_or("main"), &[]).await;
        }
        let address = self.device(id)?.address().to_string();
        for device in self.devices() {
            let link: Value = device.state().link;
            let hosts = link["role"] == "server" && link["group_id"] == info["group_id"];
            if hosts {
                let _ = self
                    .post(&device.id, "dist/setServerInfo", json!({
                        "group_id": info["group_id"], "type": "remove", "client_list": [address],
                    }))
                    .await;
            }
        }
        self.post(id, "dist/setClientInfo", json!({"group_id": ""})).await?;
        Ok(())
    }
}

fn new_group_id() -> String {
    let mut bytes = [0u8; 16];
    let _ = getrandom::fill(&mut bytes);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
