use super::*;

impl Server {
    pub(super) fn registry(&mut self) -> Result<&mut auth::Auth> {
        self.auth.as_mut().ok_or_else(denied)
    }
    pub(super) fn web_enabled(&self, ctx: &Ctx) -> bool {
        let settings = ctx.settings().get();
        self.host
            && settings["lan"] == true
            && settings["web"]["lan_enabled"] != false
            && launcher::has_web_assets()
    }
    pub(super) fn restart_iroh(&mut self, ctx: &Ctx) {
        self.internet = None;
        if self.host && ctx.settings().get()["remote"]["mode"] == "iroh" && !cfg!(test) {
            let ctx = ctx.clone();
            self.internet = Some(InternetTask(tokio::spawn(async move {
                #[cfg(not(test))]
                let Ok(Ok(seed)) = tokio::task::spawn_blocking({
                    let dir = ctx.data_dir();
                    move || transport::endpoint_secret(&dir)
                })
                .await
                else {
                    return;
                };
                #[cfg(test)]
                let seed = [0; 32];
                if transport::iroh_link::listen(ctx, seed).await.is_err() {
                    eprintln!("AMP internet connection unavailable");
                }
            })));
        }
    }
    pub(super) async fn listen(&mut self, ctx: &Ctx) -> Result<&Listener> {
        if !self.host {
            return Err(denied());
        }
        if self.listener.is_none() {
            #[cfg(test)]
            let bind: SocketAddr = "127.0.0.1:0".parse().unwrap();
            #[cfg(not(test))]
            let bind: SocketAddr = std::env::var("AMP_PAIR_BIND")
                .unwrap_or_else(|_| {
                    SocketAddr::new(
                        if ctx.settings().get()["lan"] == true {
                            amp_engine_sdk::lan::local_ip()
                        } else {
                            IpAddr::V4(std::net::Ipv4Addr::LOCALHOST)
                        },
                        18791,
                    )
                    .to_string()
                })
                .parse()
                .map_err(|_| bad())?;
            if !lan(bind.ip()) {
                return Err(denied());
            }
            let (task, certificate, address) = transport::listen(ctx.clone(), bind).await?;
            if ctx.settings().get()["lan"] == true && discovery::same_lan(address.ip()) {
                self.advertisement = Some(discovery::advertise(ctx, address, &certificate)?);
            }
            self.listener = Some(Listener {
                task,
                certificate,
                address,
            });
            // A busy HTTPS port must not take down the local admin console.
            if self.web_enabled(ctx) && self.ensure_gateway(ctx).await.is_err() {
                ctx.announce("server.web_status", json!({"running":false}));
            }
        }
        self.listener.as_ref().ok_or_else(failed)
    }
    pub(super) async fn invite(&mut self, ctx: &Ctx, controller: bool) -> Result<Value> {
        let l = self.listen(ctx).await?;
        let address = l.address.to_string();
        let certificate = l.certificate.clone();
        let fingerprint = transport::fingerprint(&certificate)?;
        let code = if controller {
            self.registry()?.issue(now(), true)?
        } else {
            self.registry()?.pair_start(now())?
        };
        let link = controller.then(|| format!("ampverse://{address}?fp={fingerprint}&code={code}"));
        let payload = link.clone().unwrap_or_else(|| {
            json!({"address":address,"certificate":certificate,"code":code}).to_string()
        });
        let qr_svg = qrcode::QrCode::new(payload)
            .map_err(|_| failed())?
            .render::<qrcode::render::svg::Color>()
            .build();
        Ok(json!(Invite {
            link,
            code,
            address,
            certificate,
            fingerprint,
            qr_svg
        }))
    }
    pub(super) fn finish(&mut self, p: Value) -> Result<Value> {
        let p: PairFinish = parse(p)?;
        let device = self
            .registry()?
            .pair_finish(&p.code, &p.device_key, now())?;
        Ok(json!({"device":device}))
    }
    pub(super) async fn connect(&mut self, ctx: &Ctx, p: Value, own: bool) -> Result<Value> {
        if self.host {
            return Err(denied());
        }
        let short = p["link"].as_str().and_then(parse_pair_link);
        let own = own || short.is_some();
        let manual = !own
            && (!p["link"].is_null()
                || (p.get("fingerprint").is_some() && p.get("certificate").is_none()));
        let Connect {
            address,
            certificate,
            code,
        } = if let Some(link) = short {
            let address = link["host"]
                .as_str()
                .and_then(|h| h.parse::<std::net::IpAddr>().ok())
                .zip(link["port"].as_u64())
                .map(|(ip, port)| SocketAddr::new(ip, port as u16));
            let (address, certificate) = if let Some(address) = address {
                // A VPN client may route to a different subnet. The server checks
                // the source network and code policy before accepting pair_lan.
                if !discovery::private(address.ip()) {
                    return Err(denied());
                }
                let certificate = manual_pair::certificate(address, link["fp"].as_str()).await?;
                (address, certificate)
            } else {
                let rows = self.cache.resolve(parse(link)?).await?;
                if rows.as_array().is_none_or(|v| v.len() != 1) {
                    return Err(ApiError::new(
                        ErrorCode::Denied,
                        "More than one server matches. Enter its IP and port.",
                    ));
                }
                let address: SocketAddr = parse(rows[0]["address"].clone())?;
                if !discovery::same_lan(address.ip()) {
                    return Err(denied());
                }
                (address, self.cache.pin(address, &rows[0]["fingerprint"])?)
            };
            if self
                .peer
                .as_ref()
                .is_some_and(|peer| peer.certificate != certificate)
            {
                return Err(ApiError::new(
                    ErrorCode::Denied,
                    "Server identity changed. Verify the server before pairing again.",
                ));
            }
            Connect {
                address,
                certificate,
                code: String::new(),
            }
        } else if own {
            let address: SocketAddr = parse(p["address"].clone())?;
            if !discovery::same_lan(address.ip()) {
                return Err(denied());
            }
            Connect {
                address,
                certificate: self.cache.pin(address, &p["fingerprint"])?,
                code: String::new(),
            }
        } else if manual {
            let (address, fp, code) = manual_pair::parse_manual(&p)?;
            Connect {
                address,
                certificate: manual_pair::certificate(address, Some(&fp)).await?,
                code,
            }
        } else {
            parse(p)?
        };
        if !lan(address.ip()) || certificate.len() > 8192 {
            return Err(bad());
        }
        let key = auth::device_key()?;
        let public = STANDARD.encode(key.verifying_key().to_bytes());
        let packet = if own {
            json!({"method":"pair_lan","params":{"name":discovery::name(ctx),"device_key":public}})
        } else if manual {
            json!({"method":"pair_controller","params":{"name":discovery::name(ctx),"device_key":public,"code":code}})
        } else {
            json!({"method":"pair_finish","params":{"code":code,"device_key":public}})
        };
        let v = transport::send(address, &certificate, packet).await?;
        let device = v["device"].as_str().ok_or_else(failed)?.to_owned();
        let peer = Peer {
            address,
            certificate,
            device,
        };
        #[cfg(all(not(test), not(target_os = "android")))]
        vault(&peer)?
            .set_secret(&key.to_bytes())
            .map_err(|_| failed())?;
        let mut s = ctx.settings().get();
        #[cfg(target_os = "android")]
        mobile_key(&peer, Some(&key))?;
        s["catalog_epoch"] = json!(format!("{:032x}", rand::random::<u128>()));
        s["remote"] = Value::Null;
        s["metadata_policy"] = Value::Null;
        s["metadata_revoked"] = json!(false);
        s["peer"] = json!(peer);
        s["server_name"] = v["name"].clone();
        s["admin_set"] = v["admin_set"].clone();
        s["controller"] = json!(own || manual);
        // Pairing a different server invalidates the previous server's fallback.
        s["remote"] = Value::Null;
        ctx.settings().set(s)?;
        self.admin_status = None;
        self.has_acoustid_key = v["has_acoustid_key"].as_bool();
        self.peer = Some(peer);
        self.key = Some(key);
        Ok(v)
    }
    pub(super) async fn send(&self, ctx: &Ctx, m: &str, p: Value) -> Result<Value> {
        let peer = self.peer.as_ref().ok_or_else(denied)?;
        let key = self.key.as_ref().ok_or_else(denied)?;
        let packet = auth::sign(key, &peer.device, m, p, now());
        let result = match transport::send_paired(ctx, peer, packet).await {
            Err(e) if m == "sync" && e.code == ErrorCode::Denied => {
                let mut cfg = ctx.settings().get();
                if !cfg["dj_source"].is_null() {
                    cfg["dj_source"] = Value::Null;
                    ctx.settings().set(cfg)?;
                }
                return Err(e);
            }
            other => other?,
        };
        if m == "sync" {
            let mut cfg = ctx.settings().get();
            let changed = result.get("direct_address").is_some_and(|address| {
                transport::apply_advertised(&mut cfg, address, &result["iroh_id"])
            });
            let scope = result["dj_owner"].as_str().map(|owner| json!({"peer":dj_identity(&peer.certificate,&peer.device),"owner":owner})).unwrap_or_default();
            if changed || cfg["dj_source"] != scope {
                cfg["dj_source"] = scope;
                ctx.settings().set(cfg)?;
            }
        }
        Ok(result)
    }
}
