//! Microsoft Purview / Exchange sensitivity-label policy parsing and
//! extended-property formatting for compliant message submission (ADR 0017).

use serde_json::{Value, json};
use std::collections::HashMap;

use crate::{Error, Result};

const LABEL_PROPERTY_SET_ID: &str = "DD4705C0-74CF-455B-9886-894DA30B31B1";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SensitivityLabel {
    pub id: String,
    pub name: String,
    pub display_name: String,
    pub order: u32,
    pub is_default: bool,
    /// True when the label requires RMS / template encryption that the native
    /// client does not yet apply. Protected labels cannot be sent natively.
    pub protected: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LabelPolicy {
    pub tenant_id: String,
    pub mandatory: bool,
    pub default_label_id: Option<String>,
    pub labels: Vec<SensitivityLabel>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LabelError {
    MandatoryMissing,
    ProtectedUnsupported,
    Unknown,
}

impl LabelPolicy {
    /// Parse `GET /compliancepolicy/api/v1.0/user/label` JSON against the
    /// verified primary tenant GUID from `StartupData`.
    pub fn parse(data: &Value, tenant_id: &str) -> Result<Self> {
        if !valid_guid(tenant_id) {
            return Err(Error::Identity);
        }
        let entries = data["value"].as_array().ok_or(Error::Protocol)?;
        let mut parent_names: HashMap<String, String> = HashMap::new();
        for entry in entries {
            if entry["IsParentLabel"] == true
                && let Some(id) = entry["Id"].as_str().filter(|s| valid_guid(s))
            {
                let label = display_name(entry);
                if !label.is_empty() {
                    parent_names.insert(id.to_ascii_lowercase(), label);
                }
            }
        }

        let mut mandatory = false;
        let mut default_label_id = None;
        let mut labels = Vec::new();
        for entry in entries {
            if entry["IsParentLabel"] == true {
                continue;
            }
            if !bool_str(&entry["Setting_enabled"]) {
                continue;
            }
            let applicable = entry["ApplicableTo"].as_str().unwrap_or_default();
            if !applicable
                .split(',')
                .any(|part| part.trim().eq_ignore_ascii_case("Email"))
            {
                continue;
            }
            let Some(id) = entry["Id"].as_str().filter(|s| valid_guid(s)) else {
                continue;
            };
            let name = entry["Name"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty() && !s.contains(';') && !s.chars().any(char::is_control))
                .unwrap_or(id);
            let leaf = display_name(entry);
            let full_display = entry["ParentId"]
                .as_str()
                .or_else(|| entry["Setting_parentid"].as_str())
                .and_then(|pid| parent_names.get(&pid.to_ascii_lowercase()))
                .map(|parent| format!("{parent} / {leaf}"))
                .unwrap_or(leaf);
            let order = entry["Setting_order"]
                .as_str()
                .and_then(|s| s.parse::<u32>().ok())
                .unwrap_or(u32::MAX);
            let is_default = bool_str(&entry["PolicySetting_default"]);
            let disable_mandatory = bool_str(&entry["PolicySetting_disablemandatoryinoutlook"]);
            if bool_str(&entry["PolicySetting_mandatory"]) && !disable_mandatory {
                mandatory = true;
            }
            let protection_type = entry["RightsProtectMessage_ProtectionType"]
                .as_str()
                .unwrap_or_default();
            let protection_disabled = entry["RightsProtectMessage_Disabled"]
                .as_str()
                .is_none_or(|s| s.eq_ignore_ascii_case("true"));
            let has_template = entry["RightsProtectMessage_TemplateId"]
                .as_str()
                .is_some_and(|s| !s.trim().is_empty());
            let protected = (!protection_disabled && !protection_type.is_empty()) || has_template;

            if is_default && !protected && default_label_id.is_none() {
                default_label_id = Some(id.to_owned());
            }
            labels.push(SensitivityLabel {
                id: id.to_owned(),
                name: name.to_owned(),
                display_name: full_display,
                order,
                is_default,
                protected,
            });
        }
        labels.sort_by(|a, b| {
            a.order
                .cmp(&b.order)
                .then(a.display_name.cmp(&b.display_name))
        });
        Ok(Self {
            tenant_id: tenant_id.to_owned(),
            mandatory,
            default_label_id,
            labels,
        })
    }

    /// Validate a chosen label ID against this policy. Fails closed on missing
    /// mandatory labels, unknown IDs, or RMS-protected labels.
    pub fn resolve(
        &self,
        chosen_id: Option<&str>,
    ) -> std::result::Result<Option<&SensitivityLabel>, LabelError> {
        match chosen_id {
            Some(id) => {
                let label = self
                    .labels
                    .iter()
                    .find(|l| l.id.eq_ignore_ascii_case(id))
                    .ok_or(LabelError::Unknown)?;
                if label.protected {
                    return Err(LabelError::ProtectedUnsupported);
                }
                Ok(Some(label))
            }
            None => {
                if self.mandatory {
                    Err(LabelError::MandatoryMissing)
                } else {
                    Ok(None)
                }
            }
        }
    }
}

impl SensitivityLabel {
    /// Build the three Exchange `SetItemField` updates observed in Outlook Web
    /// on `UpdateItem(SendAndSaveCopy)` (2026-12-21 capture).
    pub(crate) fn update_fields(&self, tenant_id: &str, set_date_iso: &str) -> Vec<Value> {
        let modify_uri = json!({
            "__type": "ExtendedPropertyUri:#Exchange",
            "PropertyName": "X-MS-Exchange-Organization-ModifySensitivityLabel",
            "DistinguishedPropertySetId": "InternetHeaders",
            "PropertyType": "String"
        });
        let msip_uri = json!({
            "__type": "ExtendedPropertyUri:#Exchange",
            "PropertyName": "msip_labels",
            "DistinguishedPropertySetId": "InternetHeaders",
            "PropertyType": "String"
        });
        let label_id_uri = json!({
            "__type": "ExtendedPropertyUri:#Exchange",
            "PropertySetId": LABEL_PROPERTY_SET_ID,
            "PropertyName": "InformationProtectionLabelId",
            "PropertyType": "String"
        });
        let msip_value = format!(
            "MSIP_Label_{id}_Enabled=True;MSIP_Label_{id}_SiteId={tenant_id};MSIP_Label_{id}_SetDate={set_date_iso};MSIP_Label_{id}_Name={name};MSIP_Label_{id}_ContentBits=1;MSIP_Label_{id}_Method=Privileged;",
            id = self.id,
            name = self.name,
        );
        vec![
            extended_update(modify_uri, format!("{tenant_id};{}", self.id)),
            extended_update(msip_uri, msip_value),
            extended_update(label_id_uri, self.id.clone()),
        ]
    }
}

fn extended_update(uri: Value, value: String) -> Value {
    json!({
        "__type": "SetItemField:#Exchange",
        "Path": uri,
        "Item": {
            "__type": "Message:#Exchange",
            "ExtendedProperty": [{
                "__type": "ExtendedPropertyType:#Exchange",
                "ExtendedFieldURI": uri,
                "Value": value
            }]
        }
    })
}

fn display_name(entry: &Value) -> String {
    entry["DisplayName_Fallback"]
        .as_str()
        .or_else(|| entry["LocaleSetting_DisplayName_default"].as_str())
        .or_else(|| entry["Name"].as_str())
        .unwrap_or_default()
        .trim()
        .to_owned()
}

fn bool_str(value: &Value) -> bool {
    value == true
        || value
            .as_str()
            .is_some_and(|s| s.eq_ignore_ascii_case("true"))
}

fn valid_guid(value: &str) -> bool {
    value.len() == 36
        && value.bytes().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => b == b'-',
            _ => b.is_ascii_hexdigit(),
        })
        && value != "00000000-0000-0000-0000-000000000000"
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_policy_json() -> Value {
        json!({
            "value": [
                {
                    "Id": "11111111-1111-1111-1111-111111111111",
                    "Name": "Internal",
                    "DisplayName_Fallback": "Internal",
                    "IsParentLabel": false,
                    "ApplicableTo": "Email, File",
                    "Setting_enabled": "true",
                    "Setting_order": "1",
                    "PolicySetting_mandatory": "true",
                    "PolicySetting_default": "true",
                    "PolicySetting_disablemandatoryinoutlook": "false"
                },
                {
                    "Id": "22222222-2222-2222-2222-222222222222",
                    "Name": "ConfidentialGroup",
                    "DisplayName_Fallback": "Confidential",
                    "IsParentLabel": true,
                    "ApplicableTo": "Email, File",
                    "Setting_enabled": "true",
                    "Setting_order": "2"
                },
                {
                    "Id": "33333333-3333-3333-3333-333333333333",
                    "Name": "ConfidentialEncrypted",
                    "DisplayName_Fallback": "All Employees (Encrypted)",
                    "ParentId": "22222222-2222-2222-2222-222222222222",
                    "IsParentLabel": false,
                    "ApplicableTo": "Email, File",
                    "Setting_enabled": "true",
                    "Setting_order": "3",
                    "PolicySetting_mandatory": "true",
                    "RightsProtectMessage_Disabled": "false",
                    "RightsProtectMessage_ProtectionType": "template",
                    "RightsProtectMessage_TemplateId": "44444444-4444-4444-4444-444444444444"
                },
                {
                    "Id": "55555555-5555-5555-5555-555555555555",
                    "Name": "DisabledLabel",
                    "DisplayName_Fallback": "Disabled",
                    "IsParentLabel": false,
                    "ApplicableTo": "Email",
                    "Setting_enabled": "false",
                    "Setting_order": "0"
                }
            ]
        })
    }

    #[test]
    fn parses_policy_enforces_mandatory_and_blocks_protected_labels() {
        let tenant = "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa";
        let policy = LabelPolicy::parse(&sample_policy_json(), tenant).unwrap();
        assert!(policy.mandatory);
        assert_eq!(
            policy.default_label_id.as_deref(),
            Some("11111111-1111-1111-1111-111111111111")
        );
        assert_eq!(policy.labels.len(), 2);
        assert_eq!(policy.labels[0].display_name, "Internal");
        assert!(!policy.labels[0].protected);
        assert_eq!(
            policy.labels[1].display_name,
            "Confidential / All Employees (Encrypted)"
        );
        assert!(policy.labels[1].protected);

        // Missing label rejected under mandatory policy.
        assert!(policy.resolve(None).is_err());
        // Protected label rejected for native send.
        assert!(
            policy
                .resolve(Some("33333333-3333-3333-3333-333333333333"))
                .is_err()
        );
        // Unknown label rejected.
        assert!(
            policy
                .resolve(Some("99999999-9999-9999-9999-999999999999"))
                .is_err()
        );
        // Unencrypted enabled label resolves and formats all 3 extended properties.
        let label = policy
            .resolve(Some("11111111-1111-1111-1111-111111111111"))
            .unwrap()
            .unwrap();
        let updates = label.update_fields(tenant, "2026-12-21T04:30:12.000Z");
        assert_eq!(updates.len(), 3);
        assert_eq!(
            updates[0]["Item"]["ExtendedProperty"][0]["Value"],
            "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa;11111111-1111-1111-1111-111111111111"
        );
        assert!(
            updates[1]["Item"]["ExtendedProperty"][0]["Value"]
                .as_str()
                .unwrap()
                .contains("MSIP_Label_11111111-1111-1111-1111-111111111111_SiteId=aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa;")
        );
        assert_eq!(
            updates[2]["Item"]["ExtendedProperty"][0]["Value"],
            "11111111-1111-1111-1111-111111111111"
        );
    }
}
