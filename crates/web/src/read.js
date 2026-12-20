// Called only in the isolated world on the inert landing document. No DOM,
// browser storage, authorization headers, cookie export or redirect following.
async function (request) {
    if (!["https://outlook.office.com","https://outlook.cloud.microsoft"].includes(location.origin)) return {invalidOrigin: true};
    const signal = AbortSignal.timeout(20000);
    let response;
    try {
        response = await fetch(request.path, {
            method: "POST", mode: "same-origin", credentials: "same-origin",
            redirect: "manual", cache: "no-store", referrerPolicy: "no-referrer",
            signal,
            headers: {"Content-Type": "application/json; charset=utf-8",
                      "Action": request.action, ...request.headers},
            body: JSON.stringify(request.body)
        });
    } catch {
        return {offline: true};
    }
    const status = response.status;
    if (status === 0 && response.type !== "opaqueredirect") return {offline: true};
    if (status !== 200) return {status};
    let data;
    try {
        data = await response.json();
    } catch {
        if (signal.aborted) return {offline: true};
        return {status};
    }
    if (!data || typeof data !== "object") return {status};
    if (request.action === "StartupData") {
        const settings = data.owaUserConfig?.SessionSettings || {};
        const {IsExplicitLogon, IsShadowMailbox, UserEmailAddress, LogonEmailAddress,
               ExternalDirectoryTenantGuid, ExternalDirectoryUserGuid, MailboxGuid} = settings;
        data = {
            owaUserConfig: {SessionSettings: {IsExplicitLogon, IsShadowMailbox,
                UserEmailAddress, LogonEmailAddress, ExternalDirectoryTenantGuid,
                ExternalDirectoryUserGuid, MailboxGuid}},
            findFolders: data.findFolders
        };
    }
    // Never forward unused response headers, attachment metadata, HTML,
    // links, user configuration or response diagnostics to the native side.
    const fields = new Set([
        "owaUserConfig","SessionSettings","IsExplicitLogon","IsShadowMailbox",
        "UserEmailAddress","LogonEmailAddress","ExternalDirectoryTenantGuid",
        "ExternalDirectoryUserGuid","MailboxGuid","findFolders","Body",
        "ResponseClass","ResponseCode","ResponseMessages","Items","RootFolder",
        "Folders","ParentFolder","FolderId","ParentFolderId","FolderClass",
        "DistinguishedFolderId","DisplayName","UnreadCount","GlobalUnreadCount",
        "TotalConversationsInView","IndexedOffset","Conversations","Conversation",
        "ConversationId","ConversationTopic","LastDeliveryTime","InstanceKey",
        "LastSender","Mailbox","Name","EmailAddress","UniqueSenders","Preview",
        "HasAttachments","ConversationNodes","TotalConversationNodesCount",
        "InternetMessageId","ParentInternetMessageId","IsRootNode",
        "SyncState","__type","ItemId","Id","From","Sender","DateTimeReceived","UniqueBody",
        "NormalizedBody","BodyType","Value","IsTruncated","IsRightsManaged"
    ]);
    const projected = JSON.stringify(data, function (key, value) {
        if (key !== "" && !Array.isArray(this) && !fields.has(key)) return undefined;
        // Forward only identifiers and an exclusion flag for protected mail.
        // Never project license data or attempt decryption.
        if (value?.ItemId && (value.IsRightsManaged || value.IsEncrypted ||
            value.IsRestricted || value.RightsManagementLicenseData)) {
            const {__type, ItemId, ConversationId} = value;
            return {__type, ItemId, ConversationId, IsRightsManaged: true};
        }
        if (key === "Value" && this.BodyType !== "Text") return undefined;
        return value;
    });
    return {status, data: JSON.parse(projected)};
}
