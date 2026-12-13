use super::*;
impl Desktop {
    pub(super) fn import_form(&mut self, ui: &mut egui::Ui) {
        ui.scope(|ui|{
            let dark=ui.visuals().dark_mode;let border=if dark{Color32::from_rgb(82,104,126)}else{Color32::from_rgb(146,164,183)};
            ui.visuals_mut().text_edit_bg_color=Some(if dark{Color32::from_rgb(30,43,59)}else{Color32::from_rgb(246,249,253)});
            ui.visuals_mut().widgets.inactive.bg_stroke=Stroke::new(1.0_f32,border);ui.visuals_mut().widgets.inactive.corner_radius=egui::CornerRadius::same(5);
            ui.add_enabled_ui(!self.import_submitting,|ui|{
                section_heading(ui,Icon::Add,BLUE,self.text("Sorgente","Source"));ui.add_space(5.0);
                ui.horizontal(|ui|{
                    let width=(ui.available_width()-99.0).max(120.0);
                    ui.add_sized([width,31.0],egui::TextEdit::singleline(&mut self.add_input).margin(Vec2::new(9.0,7.0)).hint_text(RichText::new(if self.language==Language::Italian{"Incolla un magnet o scegli un file .torrent"}else{"Paste a magnet link or choose a .torrent file"}).color(if dark{Color32::from_gray(165)}else{Color32::from_gray(105)})));
                    if ui.add_enabled(self.picker.is_none(),egui::Button::new(self.text("Sfoglia…","Browse…")).min_size(Vec2::new(92.0,31.0)).corner_radius(5.0)).clicked(){self.pick(Picker::Torrent);}
                });ui.add_space(13.0);
                egui::Frame::group(ui.style()).corner_radius(4.0).stroke(Stroke::new(1.0_f32,border.gamma_multiply(0.65))).inner_margin(8.0).show(ui,|ui|{
                    section_heading(ui,Icon::Folder,ORANGE,self.text("Salva i file in","Save files to"));ui.add_space(6.0);
                    ui.horizontal(|ui|{
                        let width=(ui.available_width()-139.0).max(120.0);
                        ui.add_sized([width,31.0],egui::TextEdit::singleline(&mut self.add_destination).margin(Vec2::new(9.0,7.0)));
                        if ui.add_enabled(self.picker.is_none(),egui::Button::new(self.text("Scegli cartella…","Choose folder…")).min_size(Vec2::new(132.0,31.0)).corner_radius(5.0)).clicked(){self.pick(Picker::Folder);}
                    });
                });ui.add_space(13.0);section_heading(ui,Icon::Folder,BLUE,self.text("Contenuto del torrent","Torrent contents"));ui.add_space(7.0);
                let height=(ui.ctx().content_rect().height()-328.0).clamp(90.0,196.0);let it=self.language==Language::Italian;let mut retry=false;
                egui::Frame::group(ui.style()).corner_radius(5.0).inner_margin(8.0).stroke(Stroke::new(1.0_f32,border.gamma_multiply(0.8))).fill(if dark{Color32::from_rgb(18,27,38)}else{Color32::from_rgb(249,251,253)}).show(ui,|ui|{
                    ui.set_min_width((ui.available_width()-1.0).max(120.0));
                    if let Some(Ok(preview))=&mut self.import_preview {
                        ui.add(egui::Label::new(RichText::new(&preview.name).strong()).truncate()).on_hover_text(&preview.name);
                        ui.horizontal(|ui|{
                            if ui.small_button(if it{"Seleziona tutto"}else{"Select all"}).clicked(){for file in &mut preview.files{file.selected=true;}}
                            if ui.small_button(if it{"Deseleziona tutto"}else{"Select none"}).clicked(){for file in &mut preview.files{file.selected=false;}}
                            let selected=preview.files.iter().filter(|f|f.selected).fold(0_u64,|s,f|s.saturating_add(f.size_bytes));let total=preview.files.iter().fold(0_u64,|s,f|s.saturating_add(f.size_bytes));ui.weak(format!("{} / {}",format_bytes(selected),format_bytes(total)));
                        });ui.separator();
                        egui::ScrollArea::vertical().id_salt("import_files").max_height((height-57.0).max(45.0)).auto_shrink([false,false]).show_rows(ui,24.0,preview.files.len(),|ui,range|{
                            for i in range{let file=&mut preview.files[i];ui.horizontal(|ui|{
                                ui.checkbox(&mut file.selected,"");icon(ui,Icon::File,BLUE);let width=(ui.available_width()-95.0).max(80.0);
                                ui.allocate_ui_with_layout(Vec2::new(width,22.0),Layout::left_to_right(Align::Center),|ui|{ui.add(egui::Label::new(&file.path).truncate()).on_hover_text(&file.path);});ui.label(format_bytes(file.size_bytes));
                            });}
                        });
                    }else{
                        ui.allocate_ui_with_layout(Vec2::new(ui.available_width(),height),Layout::centered_and_justified(egui::Direction::TopDown),|ui|{
                            if self.preview_pending{ui.vertical_centered(|ui|{ui.spinner();ui.label(self.text("Recupero dei metadati… Nessun file viene scaricato.","Fetching metadata… No payload is downloaded."));});}
                            else if let Some(Err(error))=&self.import_preview{ui.vertical_centered(|ui|{ui.colored_label(RED,error);retry=ui.button(if it{"Riprova anteprima"}else{"Retry preview"}).clicked();});}
                            else{ui.label(RichText::new(self.text("Scegli un torrent o incolla un magnet per visualizzarne i file.","Choose a torrent or paste a magnet link to preview its files.")).color(if dark{Color32::from_gray(165)}else{Color32::from_gray(105)}));}
                        });
                    }
                });if retry{self.preview_requested.clear();}
                ui.add_space(12.0);ui.checkbox(&mut self.add_remove_on_complete,if it{"Rimuovi il torrent dalla lista al completamento (conserva i file)"}else{"Remove torrent from the list on completion (keep files)"});ui.add_space(10.0);ui.separator();
                ui.add_space((ui.clip_rect().bottom()-ui.cursor().top()-46.0).clamp(0.0,80.0));
                let files=self.import_preview.as_ref().and_then(|p|p.as_ref().ok()).map(|p|p.files.iter().filter(|f|f.selected).map(|f|f.id).collect::<Vec<_>>()).unwrap_or_default();
                let ready=!files.is_empty()&&!self.add_destination.trim().is_empty()&&self.picker.is_none()&&self.preview_source==self.add_input.trim()&&!self.preview_pending;
                ui.with_layout(Layout::right_to_left(Align::Center),|ui|{
                    if ui.add_enabled(ready,egui::Button::new(RichText::new(self.text("Aggiungi e avvia","Add and start")).color(GREEN)).min_size(Vec2::new(128.0,32.0)).corner_radius(5.0)).clicked(){
                        let action=DesktopAction::ImportReviewed{source:self.preview_source.clone(),destination:self.add_destination.trim().into(),selected_files:files,remove_on_complete:self.add_remove_on_complete};match self.bridge.send(action){Ok(())=>{self.import_submitting=true;self.action_result=None;},Err(error)=>self.action_result=Some(Err(error))}
                    }
                    if ui.add(egui::Button::new(self.text("Annulla","Cancel")).min_size(Vec2::new(80.0,32.0)).corner_radius(5.0)).clicked(){self.add_open=false;}
                });
            });
        });
        if self.import_submitting {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(self.text(
                    "Applicazione della selezione e avvio…",
                    "Applying selection and starting…",
                ));
            });
        }
        if let Some(Err(error)) = &self.action_result {
            ui.colored_label(RED, error);
        }
    }
}
fn section_heading(ui: &mut egui::Ui, kind: Icon, color: Color32, text: &str) {
    ui.horizontal(|ui| {
        icon(ui, kind, color);
        ui.label(RichText::new(text).strong().size(14.0));
    });
}
