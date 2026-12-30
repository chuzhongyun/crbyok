//! Decisions depend on the applied patch, never on the downloaded cache.
use control_api::{
    ClaudeDesktopLocalizationState, ClaudeDesktopLocalizationStatus,
    ClaudeDesktopLocalizationUpdate, InstallClaudeDesktopLocalizationRequest,
};
use semver::Version;

pub(super) fn parse_version(raw: &str) -> Result<Version, String> {
    let raw = raw.trim();
    let value = raw.strip_prefix(['v', 'V']).unwrap_or(raw);
    Version::parse(value).map_err(|_| format!("无效的语言包版本号: {raw}"))
}

pub(super) fn applied_version(status: &ClaudeDesktopLocalizationStatus) -> Result<&str, String> {
    if status.state != ClaudeDesktopLocalizationState::Applied {
        return Err("汉化状态已变化，请刷新后重试".into());
    }
    status
        .applied_patch_version
        .as_deref()
        .ok_or_else(|| "无法确定已安装的汉化包版本".into())
}

pub(super) fn compare_release(
    current: &str,
    latest: &str,
) -> Result<ClaudeDesktopLocalizationUpdate, String> {
    let current = parse_version(current)?;
    let latest = parse_version(latest)?;
    Ok(ClaudeDesktopLocalizationUpdate {
        current_version: current.to_string(),
        latest_version: latest.to_string(),
        update_available: latest.cmp_precedence(&current).is_gt(),
    })
}

pub(super) fn validate_install(
    status: &ClaudeDesktopLocalizationStatus,
    request: &InstallClaudeDesktopLocalizationRequest,
    latest: Option<&str>,
) -> Result<(), String> {
    if let Some(target) = &request.update_version {
        let tag = latest.ok_or("未获取到汉化包版本")?;
        let check = compare_release(applied_version(status)?, tag)?;
        if !check.update_available || target != &check.latest_version {
            return Err("汉化包版本已变化，请重新检查更新".into());
        }
        if status
            .applied_language
            .is_some_and(|lang| lang != request.language)
        {
            return Err("当前汉化语言已变化，请刷新后重试".into());
        }
    } else if status.state == ClaudeDesktopLocalizationState::Applied
        && status.applied_language == Some(request.language)
    {
        return Err("当前语言已应用，无需重复汉化".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use control_api::ClaudeDesktopLocalizationLanguage;

    #[test]
    fn only_newer_patch_releases_are_updates() {
        for (current, latest, available) in [
            ("1.4.39", "v1.4.39", false),
            ("V1.4.39", "1.4.38", false),
            ("1.4.9", "v1.4.10", true),
            ("1.4.39", "v1.4.40", true),
            ("1.4.39-beta.2", "1.4.39", true),
            ("1.4.39", "1.4.39+build.3", false),
        ] {
            let check = compare_release(current, latest).unwrap();
            assert_eq!(check.update_available, available, "{current} -> {latest}");
        }
        assert!(compare_release("", "v1.4.39").is_err());
        assert!(compare_release("1.4.39", "latest").is_err());
    }

    #[test]
    fn install_requires_a_newer_confirmed_version_or_a_real_language_change() {
        let mut status = ClaudeDesktopLocalizationStatus {
            state: ClaudeDesktopLocalizationState::Applied,
            supported: true,
            installed: true,
            app_path: None,
            app_version: None,
            applied_language: Some(ClaudeDesktopLocalizationLanguage::ZhCn),
            applied_patch_version: Some("1.4.39".into()),
            applied_app_version: None,
            has_backup: true,
            cached_patch_version: Some("1.4.40".into()),
            source_repo: String::new(),
            job: None,
        };
        let mut request = InstallClaudeDesktopLocalizationRequest {
            language: ClaudeDesktopLocalizationLanguage::ZhCn,
            ..Default::default()
        };
        assert!(validate_install(&status, &request, None).is_err());
        request.language = ClaudeDesktopLocalizationLanguage::ZhTw;
        assert!(validate_install(&status, &request, None).is_ok());
        request.language = ClaudeDesktopLocalizationLanguage::ZhCn;
        request.update_version = Some("1.4.40".into());
        assert!(validate_install(&status, &request, Some("v1.4.40")).is_ok());
        assert!(validate_install(&status, &request, Some("v1.4.41")).is_err());
        assert!(validate_install(&status, &request, None).is_err());
        request.update_version = Some("1.4.41".into());
        for applied in [Some("1.4.41"), Some("1.4.42"), None] {
            status.applied_patch_version = applied.map(str::to_owned);
            assert!(validate_install(&status, &request, Some("v1.4.41")).is_err());
        }
        status.state = ClaudeDesktopLocalizationState::Outdated;
        request.update_version = None;
        assert!(validate_install(&status, &request, None).is_ok());
    }
}
