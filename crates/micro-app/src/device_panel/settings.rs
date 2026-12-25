use super::*;

impl DevicePanel {
    pub(super) fn change_device_setting(
        &mut self,
        device: Device,
        setting: device_backend::tools::Setting,
        value: &'static str,
        cx: &mut Context<Self>,
    ) {
        if self.settings_task.is_some() {
            return;
        }
        let ios = device.platform == Platform::Ios;
        let summary = match setting {
            device_backend::tools::Setting::Appearance => format!("UI appearance {value}"),
            device_backend::tools::Setting::TextSize => format!("UI text size {value}"),
            _ => format!("UI setting {value}"),
        };
        let key = device.routing_key();
        let job = cx.background_executor().spawn(async move {
            device_backend::tools::perform(
                &device,
                &device_backend::tools::Action::Configure(setting, value),
            )?;
            device_backend::tools::inspect(&device)
        });
        self.settings_task = Some(cx.spawn(async move |entity, cx| {
            let result = job.await;
            let _ = entity.update(cx, |panel, cx| {
                if panel.selected.as_ref() != Some(&key) {
                    return;
                }
                panel.settings_task = None;
                match result {
                    Ok(settings) => {
                        panel.device_settings = Some(settings);
                        if ios {
                            panel
                                .event_log
                                .update(cx, |events, cx| events.record(&summary, cx));
                        }
                    }
                    Err(error) => panel.errors = vec![error],
                }
                cx.notify();
            });
        }));
    }

    pub(super) fn refresh_device_settings(&mut self, device: Device, cx: &mut Context<Self>) {
        let key = device.routing_key();
        let job = cx
            .background_executor()
            .spawn(async move { device_backend::tools::inspect(&device) });
        self.settings_task = Some(cx.spawn(async move |entity, cx| {
            let result = job.await;
            let _ = entity.update(cx, |panel, cx| {
                if panel.selected.as_ref() != Some(&key) {
                    return;
                }
                panel.settings_task = None;
                panel.device_settings = result.ok();
                cx.notify();
            });
        }));
    }
}
