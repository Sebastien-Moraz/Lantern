//! Sign-in (Quick Connect or password) and sign-out.

use serde_json::json;

use super::{AuthResult, Client, PublicInfo, QuickConnect, Result};

impl Client {
    pub fn public_info(&self) -> Result<PublicInfo> {
        self.get_json("/System/Info/Public", &[])
    }

    pub fn quick_connect_enabled(&self) -> bool {
        self.get_json::<bool>("/QuickConnect/Enabled", &[]).unwrap_or(false)
    }

    /// Starts Quick Connect: the code is to be approved in Jellyfin
    /// (Settings → Quick Connect) from a device that is already signed in.
    pub fn quick_connect_start(&self) -> Result<QuickConnect> {
        self.post_json("/QuickConnect/Initiate", &json!({}))
    }

    /// `true` once the code has been approved.
    pub fn quick_connect_check(&self, secret: &str) -> Result<bool> {
        Ok(self.get_json::<QuickConnect>("/QuickConnect/Connect", &[("secret", secret)])?.authenticated)
    }

    pub fn quick_connect_finish(&self, secret: &str) -> Result<AuthResult> {
        self.post_json("/Users/AuthenticateWithQuickConnect", &json!({ "Secret": secret }))
    }

    pub fn login_password(&self, user: &str, password: &str) -> Result<AuthResult> {
        self.post_json("/Users/AuthenticateByName", &json!({ "Username": user, "Pw": password }))
    }

    /// Server-side logout (the token is no longer valid).
    pub fn logout(&self) {
        let _ = self.post("/Sessions/Logout", None);
    }
}
