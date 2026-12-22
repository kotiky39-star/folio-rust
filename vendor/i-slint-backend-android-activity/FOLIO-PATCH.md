Source: crates.io i-slint-backend-android-activity 1.19.1. Upstream licensing notices
are retained unchanged. Android libraries, Java helper and build script are the same
source the unpatched Slint build already uses; no installer binary or APK is bundled.
Folio added folio_volume.rs, the thread-local handler at the end of lib.rs, and one
optional arm in AndroidWindowAdapter::process_inputs. With no handler, disabled
preference, unfocused window or non-reader screen, system volume works unchanged.
This exists because upstream maps both Android volume key codes to None. Validate on
real hardware; the host test only validates key-pair ownership. No accessibility
service, global key hook, device setting or extra Android permission is involved.
