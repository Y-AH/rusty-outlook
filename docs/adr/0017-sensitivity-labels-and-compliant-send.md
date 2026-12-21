---
status: Accepted
date: 2026-12-21
---

# Load sensitivity-label policy and enforce labels on native send

Amends the submission block in [ADR 0015](0015-mailbox-composition.md).

## Context

ADR 0015 blocked native `SendAndSaveCopy` submission until Rusty Outlook
could determine the mailbox's effective sensitivity-label policy and apply the
chosen label. The [2026-12-21 capture](../contracts/outlook-web.md#oauth2-pkce-and-token-lifecycle-on-2026-12-21)
confirmed both endpoints on `outlook.cloud.microsoft`:

- `GET /compliancepolicy/api/v1.0/user/label?$filter=applicableTo%20has%20%27Email%27`
  returns the tenant's sensitivity labels, parent/child grouping, enabled
  status, mandatory/default flags and RMS protection settings.
- `POST /owa/service.svc?action=UpdateItem` (`MessageDisposition: SendAndSaveCopy`)
  applies the chosen label via three Exchange extended properties:
  `X-MS-Exchange-Organization-ModifySensitivityLabel`, `msip_labels` and
  `InformationProtectionLabelId` (property set
  `DD4705C0-74CF-455B-9886-894DA30B31B1`).

## Decision

1. **Fetch policy on connect.** Load `/compliancepolicy/api/v1.0/user/label`
   after primary mailbox verification. Parse enabled leaf email labels against
   the verified tenant GUID from `StartupData`. If the policy cannot be fetched
   or parsed, continue normal reading and draft saving while keeping native
   submission blocked (`DraftResult::LabelPolicyUnavailable`).
2. **Fail closed on mandatory and encrypted labels.** Present selectable
   unencrypted labels in the compose pane, pre-selecting any non-protected
   default label. Refuse native submission when a mandatory policy has no
   selected label or when a label requires RMS/template encryption
   (`RightsProtectMessage_Disabled == "false"` or a protection template ID);
   direct users to Outlook Web for encrypted labels.
3. **Apply all three MSIP extended properties.** Require an explicit label
   selection on `DraftCommand::Send(SavedDraft, Option<String>)`, revalidate it
   against the loaded `LabelPolicy` immediately before dispatch, and attach all
   three extended properties to `UpdateItem(SendAndSaveCopy)`.

## Consequences

- Compliant unencrypted mail can be labeled and sent natively once the policy
  is loaded and verified.
- RMS-encrypted / template-protected labels and downgrade-justification flows
  remain Outlook-only until encryption/justification support is separately
  verified.
- Live verification on an approved self-addressed test message is still
  required to confirm the effective label on the received copy.
