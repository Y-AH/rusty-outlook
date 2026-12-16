// Called only in the isolated world on the inert landing document. No DOM,
// browser storage, authorization headers, cookie export or redirect following.
async function (request) {
    if (!["https://outlook.office.com","https://outlook.cloud.microsoft"].includes(location.origin)) return {status: 401};
    let response;
    try {
        response = await fetch(request.path, {
            method: "POST", mode: "same-origin", credentials: "same-origin",
            redirect: "manual", cache: "no-store", referrerPolicy: "no-referrer",
            signal: AbortSignal.timeout(20000),
            headers: {"Content-Type": "application/json; charset=utf-8",
                      "Action": request.action, ...request.headers},
            body: JSON.stringify(request.body)
        });
    } catch {
        return {offline: true};
    }
    const status = response.status;
    if (status !== 200) return {status};
    let data;
    try {
        data = await response.json();
    } catch {
        return {status};
    }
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
    return {status, data};
}
