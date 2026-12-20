// Called only in the isolated world on the inert landing document. No DOM,
// browser storage, cookie export, redirect following or credential logging.
// The adapter may supply the browser session's own in-memory application
// authorization and routing headers for this same origin and session only.
async function (request) {
    if (!["https://outlook.office.com","https://outlook.cloud.microsoft"].includes(location.origin)) return {invalidOrigin: true};
    if (request.origin && location.origin !== request.origin) return {invalidOrigin: true};
    const download = request.action === "GetFileAttachment";
    const signal = AbortSignal.timeout(20000);
    let response;
    try {
        response = await fetch(request.path, {
            method: download ? "GET" : "POST", mode: "same-origin", credentials: "same-origin",
            redirect: "manual", cache: "no-store", referrerPolicy: "no-referrer",
            signal,
            headers: {"Content-Type": "application/json; charset=utf-8",
                      "Action": request.action,
                      "X-OWA-CorrelationId": crypto.randomUUID(),
                      ...request.headers},
            body: JSON.stringify(request.body)
        });
    } catch {
        return {offline: true};
    }
    const status = response.status;
    if (status === 0 && response.type !== "opaqueredirect") return {offline: true};
    if (status !== 200) return {status};
    if (download) {
        // Only a bounded binary response on the fixed service origin. Do not
        // pass through filenames, redirects, login HTML or response headers.
        const max = 8 * 1024 * 1024;
        if (!response.body || !/^(attachment|inline)\b/i.test(response.headers.get("content-disposition") || ""))
            return {status};
        const reader = response.body.getReader();
        const bytes = new Uint8Array(max);
        let size = 0;
        try {
            for (;;) {
                const {done,value} = await reader.read();
                if (done) break;
                if (value.length > max - size) {
                    await reader.cancel();
                    return {status, data:{tooLarge:true}};
                }
                bytes.set(value,size);
                size += value.length;
            }
        } catch { return {offline:true}; }
        // Each non-final chunk is a whole number of base64 triples.
        const parts = [];
        for (let i=0; i<size; i+=24576)
            parts.push(btoa(String.fromCharCode(...bytes.subarray(i,Math.min(size,i+24576)))));
        return {status, data:{Content:parts.join("")}};
    }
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
    // Never forward unused response headers, user
    // configuration or response diagnostics to the native side.
    const fields = new Set([
        "owaUserConfig","SessionSettings","IsExplicitLogon","IsShadowMailbox",
        "UserEmailAddress","LogonEmailAddress","ExternalDirectoryTenantGuid",
        "ExternalDirectoryUserGuid","MailboxGuid","findFolders","Body",
        "ResponseClass","ResponseCode","ResponseMessages","Items","RootFolder",
        "Folders","ParentFolder","FolderId","ParentFolderId","FolderClass","IsHidden",
        "DistinguishedFolderId","DisplayName","UnreadCount","GlobalUnreadCount",
        "TotalConversationsInView","IndexedOffset","Conversations","Conversation",
        "ConversationId","ConversationTopic","LastDeliveryTime","InstanceKey",
        "LastSender","Mailbox","Name","EmailAddress","UniqueSenders","Preview",
        "HasAttachments","ConversationNodes","TotalConversationNodesCount",
        "InternetMessageId","ParentInternetMessageId","IsRootNode",
        "SyncState","__type","ItemId","Id","From","Sender","DateTimeReceived","UniqueBody",
        "NormalizedBody","BodyType","Value","IsTruncated","IsRightsManaged",
        "AttachmentId","ContentType","IsRead","IsDraft","ReplyTo","ToRecipients","CcRecipients","Attachments","Size","IsInline"
    ]);
    if (request.compose) {
        for (const key of ["Subject","ChangeKey","BccRecipients","RoutingType","ItemClass",
            "IsSubmitted","HasAttachments","InReplyTo","IsDeliveryReceiptRequested",
            "IsReadReceiptRequested","IsSendIndividually"]) fields.add(key);
    }
    const readsMessages = request.action === "GetConversationItems" || request.action === "GetItem";
    const bodies = new WeakSet();
    let htmlBudget = 2 * 1024 * 1024;
    const projected = JSON.stringify(data, function (key, value) {
        if (key !== "" && !Array.isArray(this) && !fields.has(key)) return undefined;
        // Forward only identifiers and an exclusion flag for protected mail.
        // Never project license data or attempt decryption.
        if (value?.ItemId && (value.IsRightsManaged || value.IsEncrypted ||
            value.IsRestricted || value.RightsManagementLicenseData)) {
            const {__type, ItemId, ConversationId} = value;
            return {__type, ItemId, ConversationId, IsRightsManaged: true};
        }
        if (key === "Attachments") {
            if (!Array.isArray(value)) return undefined;
            if (request.action === "CreateAttachment") {
                if (value.length !== 1) return [];
                const a = value[0];
                return [{__type:a?.__type,AttachmentId:a?.AttachmentId}];
            }
            if (!readsMessages) return undefined;
            return value.slice(0, request.compose ? 101 : 100).map(a => ({
                __type:a?.__type,AttachmentId:a?.AttachmentId,ContentType:a?.ContentType,
                Name:a?.Name, Size:a?.Size, IsInline:a?.IsInline
            }));
        }
        if (key === "ReplyTo" || key === "ToRecipients" || key === "CcRecipients" || key === "BccRecipients") {
            if (!readsMessages || !Array.isArray(value)) return undefined;
            return value.slice(0, request.compose ? 101 : 100).map(r => {
                const {Name,EmailAddress,RoutingType} = r?.Mailbox ?? r ?? {};
                return {Name, EmailAddress, RoutingType};
            });
        }
        // Only complete, bounded HTML on an ordinary message may reach
        // the Rust text extractor. Never parse markup in the browser.
        if ((request.compose && key === "Body" && this.ItemId) || key === "UniqueBody" || key === "NormalizedBody") {
            if (!readsMessages || !this.ItemId || this.__type !== "Message:#Exchange"
                || !value || typeof value !== "object" || Array.isArray(value)) return undefined;
            bodies.add(value);
        }
        if (key === "Value") {
            if (!bodies.has(this) || typeof value !== "string") return undefined;
            if (this.BodyType === "Text") return value;
            if (this.BodyType !== "HTML" || this.IsTruncated || value.length > 262144
                || value.length > htmlBudget) return undefined;
            htmlBudget -= value.length;
        }
        return value;
    });
    return {status, data: JSON.parse(projected)};
}
