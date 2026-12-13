use super::*;

impl Desktop {
    pub(super) fn settings(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            icon(ui, Icon::Settings, BLUE);
            ui.heading(self.text("Preferenze", "Preferences"));
        });
        let search_hint = self
            .text("Cerca nelle impostazioni…", "Search settings…")
            .to_owned();
        ui.add(
            egui::TextEdit::singleline(&mut self.setting_filter)
                .margin(Vec2::new(10.0, 7.0))
                .hint_text(search_hint)
                .desired_width(f32::INFINITY),
        );
        ui.add_space(8.0);
        let needle = self.setting_filter.to_lowercase();
        let height = ui.available_height().max(250.0);
        ui.horizontal_top(|ui|{
            ui.allocate_ui_with_layout(Vec2::new(172.0,height),Layout::top_down(Align::LEFT),|ui|{
                for (key,it,en,kind,color) in [("ui","Aspetto e lingua","Appearance",Icon::User,BLUE),("colors","Colori stato","State colors",Icon::Tag,PURPLE),("storage","Download e cartelle","Downloads",Icon::Folder,ORANGE),("transfer","Velocità","Speed",Icon::Down,GREEN),("network","Connessioni","Connection",Icon::Server,PURPLE),("geo","Mappa e IP","Map and IP",Icon::User,BLUE),("stats","Statistiche","Statistics",Icon::Info,PURPLE)] {
                    ui.horizontal(|ui|{icon(ui,kind,color);ui.selectable_value(&mut self.setting_category,key.into(),if self.language==Language::Italian {it}else{en});});
                }
                ui.add_space(12.0);
                ui.checkbox(&mut self.advanced_settings,if self.language==Language::Italian {"Opzioni avanzate"}else{"Advanced options"});
                if self.advanced_settings {for (key,label) in [("queue","Code / Queues"),("api","API"),("extensions","Plugin")]{ui.selectable_value(&mut self.setting_category,key.into(),label);}}
            });
            ui.separator();
            let width=ui.available_width();
            ui.allocate_ui_with_layout(Vec2::new(width,height),Layout::top_down(Align::LEFT),|ui|{
                egui::ScrollArea::vertical().id_salt("settings_scroll").max_height(height-5.0).auto_shrink([false,false]).show(ui,|ui|{
                    let mut groups=BTreeMap::<String,Vec<SettingView>>::new();
                    for setting in &self.snapshot.settings {
                        if matches!(setting.key.as_str(),"ui.layout"|"ui.setup_language_applied"){continue;}
                        let category=setting.key.split('.').next().unwrap_or("");
                        let matches=if needle.is_empty(){category==self.setting_category}else{format!("{} {} {}",setting.key,setting.label,setting_label(setting,self.language)).to_lowercase().contains(&needle)};
                        if matches && (self.advanced_settings || setting_supported(&setting.key)){groups.entry(category.into()).or_default().push(setting.clone());}
                    }
                    if groups.is_empty(){ui.label(self.text("Nessuna impostazione corrispondente.","No matching settings."));}
                    for (category,settings) in groups {
                        egui::Frame::group(ui.style()).corner_radius(7.0).inner_margin(12.0).show(ui,|ui|{
                            ui.set_min_width((width-34.0).max(220.0));
                            ui.label(RichText::new(category_title(&category,self.language)).strong().color(BLUE));ui.add_space(4.0);ui.separator();ui.add_space(8.0);
                            egui::Grid::new(("settings_category",&category)).num_columns(2).spacing(Vec2::new(16.0,13.0)).show(ui,|ui|{
                                for setting in &settings {
                                    ui.push_id(&setting.key,|ui|{ui.add_sized([((width-50.0)*0.4).clamp(120.0,220.0),24.0],egui::Label::new(setting_label(setting,self.language)).halign(Align::LEFT).wrap()).on_hover_text(&setting.description);});
                                    self.setting_input(ui,setting,((width-50.0)*0.5).clamp(145.0,300.0));ui.end_row();
                                }
                            });
                            ui.add_space(12.0);ui.separator();
                            if category=="transfer" {ui.label(RichText::new(self.text("Limiti globali immediati · minimo 16 KiB/s · ∞ per nessun limite","Immediate global limits · minimum 16 KiB/s · ∞ for unlimited")).small().weak());}
                            if category=="network" || category=="stats" {ui.label(RichText::new(self.text("Le modifiche richiedono il riavvio del programma.","Changes require an application restart.")).small().weak());}
                            if category=="colors" && ui.button(self.text("Ripristina colori predefiniti","Restore default colors")).clicked() {
                                for (key,_,_,value) in palette::STATE_COLORS {self.setting_drafts.insert((*key).into(),(*value).into());}
                            }
                            let changes:Vec<_>=settings.iter().filter(|s|setting_supported(&s.key)).filter_map(|s|self.setting_drafts.get(&s.key).filter(|v|**v!=s.requested_value).map(|v|(s.key.clone(),v.clone()))).collect();
                            ui.with_layout(Layout::right_to_left(Align::Center),|ui|{
                                if ui.add_enabled(!changes.is_empty(),egui::Button::new(self.text("Applica categoria","Apply category"))).clicked(){
                                    if let Some((_,theme))=changes.iter().find(|(k,_)|k=="ui.theme"){ui.ctx().set_theme(match theme.as_str(){"light"=>egui::ThemePreference::Light,"dark"=>egui::ThemePreference::Dark,_=>egui::ThemePreference::System});}
                                    self.submit(DesktopAction::SetSettings{values:changes.clone()});
                                }
                                if ui.add_enabled(!changes.is_empty(),egui::Button::new(self.text("Annulla modifiche","Reset changes"))).clicked(){for s in &settings{self.setting_drafts.insert(s.key.clone(),s.requested_value.clone());}}
                            });
                        });
                        ui.add_space(10.0);
                    }
                    if let Some(result)=&self.action_result {match result{Err(error)=>{ui.colored_label(RED,error);},Ok(message)=>{ui.label(RichText::new(message).small().weak());}}}
                });
            });
        });
    }

    fn setting_input(&mut self, ui: &mut egui::Ui, setting: &SettingView, width: f32) {
        let mut draft = self
            .setting_drafts
            .get(&setting.key)
            .cloned()
            .unwrap_or_else(|| setting.requested_value.clone());
        let enabled = !setting.read_only && setting_supported(&setting.key);
        ui.push_id((&setting.key, "input"), |ui| {
            ui.add_enabled_ui(enabled, |ui| {
                if setting.key.starts_with("colors.") {
                    let mut rgb = palette::parse_color(&draft).unwrap_or([46, 143, 220]);
                    if ui.color_edit_button_srgb(&mut rgb).changed() {
                        draft = format!("#{:02X}{:02X}{:02X}", rgb[0], rgb[1], rgb[2]);
                    }
                } else if setting.boolean || setting.allowed == "Boolean" {
                    let mut value = draft == "true";
                    if ui
                        .checkbox(&mut value, self.text("Abilitato", "Enabled"))
                        .changed()
                    {
                        draft = value.to_string();
                    }
                } else if !setting.choices.is_empty() {
                    egui::ComboBox::from_id_salt("choice")
                        .width(width)
                        .selected_text(choice_label(&draft, self.language))
                        .show_ui(ui, |ui| {
                            for value in &setting.choices {
                                if setting.key.starts_with("transfer.") && value == "blocked" {
                                    continue;
                                }
                                ui.selectable_value(
                                    &mut draft,
                                    value.clone(),
                                    choice_label(value, self.language),
                                );
                            }
                        });
                } else if let Some((min, max)) = setting.integer_range {
                    if setting.key.ends_with("_bps") {
                        let mut value = draft.parse::<f64>().unwrap_or(1048576.0) / 1024.0;
                        if ui
                            .add(
                                egui::DragValue::new(&mut value)
                                    .range(16.0..=(u32::MAX as f64 / 1024.0))
                                    .speed(16.0)
                                    .suffix(" KiB/s"),
                            )
                            .changed()
                        {
                            draft = ((value * 1024.0).round() as u64).to_string();
                        }
                    } else {
                        let mut value = draft.parse::<u64>().unwrap_or(min);
                        if ui
                            .add(egui::DragValue::new(&mut value).range(min..=max).speed(1.0))
                            .changed()
                        {
                            draft = value.to_string();
                        }
                    }
                } else if setting.key == "network.bind_address" {
                    egui::ComboBox::from_id_salt("bind")
                        .width(width)
                        .selected_text(&draft)
                        .show_ui(ui, |ui| {
                            for (v, it, en) in [
                                ("0.0.0.0", "Tutte le interfacce IPv4", "All IPv4 interfaces"),
                                ("127.0.0.1", "Solo computer locale", "This computer only"),
                                ("::", "Tutte le interfacce IPv6", "All IPv6 interfaces"),
                            ] {
                                ui.selectable_value(&mut draft, v.into(), self.text(it, en));
                            }
                        });
                } else {
                    ui.vertical(|ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut draft)
                                .desired_width(width)
                                .margin(Vec2::new(9.0, 7.0))
                                .hint_text(self.text("Facoltativo", "Optional")),
                        );
                        let picker = match setting.key.as_str() {
                            "storage.download_directory" => Some(Picker::Folder),
                            "geo.dataset_path" | "extensions.python_executable" => {
                                Some(Picker::File)
                            }
                            _ => None,
                        };
                        if let Some(picker) = picker {
                            if ui.small_button(self.text("Sfoglia…", "Browse…")).clicked() {
                                self.setting_picker = Some(setting.key.clone());
                                self.pick(picker);
                            }
                        }
                    });
                }
            })
        });
        if !enabled {
            ui.weak(self.text("Non disponibile", "Unavailable"));
        }
        self.setting_drafts.insert(setting.key.clone(), draft);
    }
}

fn setting_label(setting: &SettingView, language: Language) -> String {
    if let Some((_, it, en, _)) = palette::STATE_COLORS.iter().find(|r| r.0 == setting.key) {
        return if language == Language::Italian {
            it.to_string()
        } else {
            en.to_string()
        };
    }
    if language == Language::Italian {
        return setting.label.replace(" (byte/s)", " (KiB/s)");
    }
    match setting.key.as_str() {
        "storage.download_directory" => "Default download folder",
        "ui.language" => "Language",
        "ui.theme" => "Theme",
        "ui.refresh_ms" => "Refresh interval (ms)",
        "ui.zoom_percent" => "Interface scale (%)",
        "ui.hide_ip" => "Hide IP address in status bar",
        "ui.sidebar" => "Show sidebar",
        "ui.details" => "Show details panel",
        "transfer.download_mode" => "Download mode",
        "transfer.upload_mode" => "Upload mode",
        "transfer.download_bps" => "Download limit (KiB/s)",
        "transfer.upload_bps" => "Upload limit (KiB/s)",
        "network.bind_address" => "Bind address",
        "network.listen_port" => "BitTorrent listening port",
        "network.dht" => "DHT for public torrents",
        "network.lsd" => "Local peer discovery",
        "geo.map_style" => "Map style",
        "geo.enabled" => "Enable geolocation",
        "geo.dataset_path" => "Local GeoIP dataset",
        "geo.client_auto_ip" => "Detect public IP automatically",
        "geo.client_public_ip" => "Manual public IP (optional)",
        "geo.client_latitude" => "Client latitude (optional)",
        "geo.client_longitude" => "Client longitude (optional)",
        "geo.cache_entries" => "Geolocation cache entries",
        "geo.queue_entries" => "Pending geolocation lookups",
        "stats.aggregate_ms" => "Sampling interval (ms)",
        "stats.trace_max_bytes" => "Maximum trace storage (bytes)",
        _ => &setting.label,
    }
    .into()
}

fn setting_supported(key: &str) -> bool {
    key.starts_with("colors.")
        || key.starts_with("ui.")
        || matches!(key, "stats.aggregate_ms" | "stats.trace_max_bytes")
        || key.starts_with("geo.")
        || key == "storage.download_directory"
        || matches!(
            key,
            "transfer.download_mode"
                | "transfer.upload_mode"
                | "transfer.download_bps"
                | "transfer.upload_bps"
                | "network.bind_address"
                | "network.listen_port"
                | "network.dht"
                | "network.lsd"
        )
}
fn category_title(key: &str, l: Language) -> &str {
    let it = l == Language::Italian;
    match key {
        "colors" => {
            if it {
                "Colori degli stati torrent"
            } else {
                "Torrent state colors"
            }
        }
        "ui" => {
            if it {
                "Aspetto, tema e lingua"
            } else {
                "Appearance, theme and language"
            }
        }
        "storage" => {
            if it {
                "Percorsi e download"
            } else {
                "Paths and downloads"
            }
        }
        "transfer" => {
            if it {
                "Limiti globali di velocità"
            } else {
                "Global speed limits"
            }
        }
        "network" => {
            if it {
                "Rete e connessioni"
            } else {
                "Network and connections"
            }
        }
        "geo" => {
            if it {
                "Mappa geografica e indirizzo IP"
            } else {
                "Geographic map and IP address"
            }
        }
        "stats" => {
            if it {
                "Statistiche e registrazioni"
            } else {
                "Statistics and recording"
            }
        }
        "queue" => {
            if it {
                "Gestione coda"
            } else {
                "Queue management"
            }
        }
        "extensions" => "Plugin",
        other => other,
    }
}
fn choice_label(value: &str, l: Language) -> &str {
    let it = l == Language::Italian;
    match value {
        "unlimited" => {
            if it {
                "Illimitato (∞)"
            } else {
                "Unlimited (∞)"
            }
        }
        "limited" => {
            if it {
                "Limite personalizzato"
            } else {
                "Custom limit"
            }
        }
        "light" => {
            if it {
                "Chiaro"
            } else {
                "Light"
            }
        }
        "dark" => {
            if it {
                "Scuro"
            } else {
                "Dark"
            }
        }
        "system" => {
            if it {
                "Segui il sistema"
            } else {
                "System"
            }
        }
        "it" => "Italiano",
        "en" => "English",
        "street" => {
            if it {
                "Stradale · OpenStreetMap"
            } else {
                "Street · OpenStreetMap"
            }
        }
        "offline" => {
            if it {
                "Confini offline · Natural Earth"
            } else {
                "Offline outlines · Natural Earth"
            }
        }
        other => other,
    }
}
