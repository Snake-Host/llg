use std::path::PathBuf;
use windows::core::{BSTR, GUID};
use windows::Win32::Foundation::VARIANT_BOOL;
use windows::Win32::NetworkManagement::WindowsFirewall::{
    INetFwPolicy2, INetFwRule, NET_FW_ACTION_ALLOW, NET_FW_PROFILE2_ALL, NET_FW_RULE_DIR_IN,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED,
};

const CLSID_NET_FW_POLICY2: GUID =
    GUID::from_u128(super::windows_parse::NET_FW_POLICY2_CLSID_U128);
const CLSID_NET_FW_RULE: GUID = GUID::from_u128(super::windows_parse::NET_FW_RULE_CLSID_U128);

pub fn ensure_rules(rules: &[(String, PathBuf)]) -> Result<(), String> {
    if rules.is_empty() {
        return Ok(());
    }
    for (name, exe) in rules {
        if !exe.is_file() {
            return Err(format!(
                "firewall target executable for '{name}' not found: {}",
                exe.display()
            ));
        }
    }
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let policy: INetFwPolicy2 = CoCreateInstance(&CLSID_NET_FW_POLICY2, None, CLSCTX_ALL)
            .map_err(|err| format!("failed to open Windows Firewall policy: {err}"))?;
        let fw_rules = policy
            .Rules()
            .map_err(|err| format!("failed to read Windows Firewall rules: {err}"))?;
        for (name, exe) in rules {
            let rule_name = BSTR::from(name.as_str());
            let _ = fw_rules.Remove(&rule_name);
            let rule: INetFwRule = CoCreateInstance(&CLSID_NET_FW_RULE, None, CLSCTX_ALL)
                .map_err(|err| format!("failed to create firewall rule '{name}': {err}"))?;
            rule.SetName(&rule_name)
                .map_err(|err| format!("failed to set firewall rule name '{name}': {err}"))?;
            rule.SetDescription(&BSTR::from("LossLessGaming component"))
                .map_err(|err| format!("failed to set firewall rule description '{name}': {err}"))?;
            rule.SetApplicationName(&BSTR::from(exe.to_string_lossy().as_ref()))
                .map_err(|err| format!("failed to set firewall rule program '{name}': {err}"))?;
            rule.SetDirection(NET_FW_RULE_DIR_IN)
                .map_err(|err| format!("failed to set firewall rule direction '{name}': {err}"))?;
            rule.SetAction(NET_FW_ACTION_ALLOW)
                .map_err(|err| format!("failed to set firewall rule action '{name}': {err}"))?;
            rule.SetEnabled(VARIANT_BOOL(-1))
                .map_err(|err| format!("failed to enable firewall rule '{name}': {err}"))?;
            rule.SetProfiles(NET_FW_PROFILE2_ALL.0)
                .map_err(|err| format!("failed to set firewall rule profile '{name}': {err}"))?;
            fw_rules
                .Add(&rule)
                .map_err(|err| format!("failed to add firewall rule '{name}': {err}"))?;
        }
    }
    Ok(())
}
