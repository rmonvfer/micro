use super::*;
use micro_device::device_hosts::SshDeviceHost;

impl DevicePanel {
    pub(super) fn switch_source(&mut self, source: Option<SshDeviceHost>, cx: &mut Context<Self>) {
        if self.source == source && self.missing_source.is_none() {
            cx.notify();
            return;
        }
        self.source = source;
        self.missing_source = None;
        self.reset_source_state(true, cx);
        self.refresh(cx);
        cx.emit(DeviceStateChanged);
    }
}
