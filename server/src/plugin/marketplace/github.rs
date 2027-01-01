//! Direct topic search when the published Magpie discovery index is unavailable.
//! Limit reads and latency; return completed results and signal a partial scan.
use super::{
    tagged::{valid_repo, Tagged},
    *,
};
use crate::plugin::magpie::Package;
use futures_util::{stream, StreamExt};
use serde_json::Value;

#[derive(Deserialize)]
struct Search {
    total_count: usize,
    incomplete_results: bool,
    items: Vec<Repo>,
}

#[derive(Deserialize)]
struct Repo {
    full_name: String,
    archived: bool,
    fork: bool,
    stargazers_count: u64,
    description: Option<String>,
}

async fn json(client: &reqwest::Client, url: &str) -> Result<Option<Value>> {
    let mut response = client
        .get(url)
        .header("user-agent", "CR-BYOK")
        .send()
        .await?;
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    response.error_for_status_ref()?;
    let mut body = vec![];
    while let Some(chunk) = response.chunk().await? {
        if body.len() + chunk.len() > 2 * 1024 * 1024 {
            return Err(Error::PayloadTooLarge(2 * 1024 * 1024));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(Some(serde_json::from_slice(&body)?))
}

pub(super) fn same_repo(repository: &Value, repo: &str) -> bool {
    let Some(url) = repository.as_str().or_else(|| repository["url"].as_str()) else {
        return false;
    };
    let url = url
        .trim()
        .trim_start_matches("git+")
        .trim_end_matches('/')
        .trim_end_matches(".git");
    [
        "https://github.com/",
        "git://github.com/",
        "ssh://git@github.com/",
        "git@github.com:",
        "github:",
    ]
    .iter()
    .find_map(|p| url.strip_prefix(p))
    .unwrap_or(url)
    .eq_ignore_ascii_case(repo)
}

fn directory(marker: &Value) -> Option<String> {
    let path = marker["path"].as_str()?.trim();
    if matches!(path, "." | "package.json") {
        return Some(String::new());
    }
    let path = path
        .trim_start_matches("./")
        .trim_end_matches('/')
        .trim_end_matches("/package.json");
    if path.is_empty()
        || path.len() > 200
        || !path.split('/').all(|s| {
            !matches!(s, "" | "." | "..")
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._@+-".contains(&b))
        })
    {
        return None;
    }
    Some(format!("{path}/"))
}

async fn read(client: &reqwest::Client, r: Repo) -> Result<Option<Tagged>> {
    let repo = r.full_name;
    let root = format!("https://raw.githubusercontent.com/{repo}/HEAD/");
    let dir = match json(client, &format!("{root}magpie-plugin.json")).await? {
        None => String::new(),
        Some(marker) => match directory(&marker) {
            Some(path) => path,
            None => return Ok(None),
        },
    };
    let Some(pkg) = json(client, &format!("{root}{dir}package.json")).await? else {
        return Ok(None);
    };
    let Some(package) = pkg["name"]
        .as_str()
        .filter(|s| validate_npm_package_name(s).is_ok())
    else {
        return Ok(None);
    };
    let manifest: Package = serde_json::from_value(pkg.clone())?;
    if manifest.require_provider().is_err() {
        return Ok(None);
    }
    let mut version = pkg["version"].as_str().unwrap_or_default().to_owned();
    let mut spec = format!("github:{repo}");
    let npm = format!(
        "https://registry.npmjs.org/{}/latest",
        package.replace('/', "%2f")
    );
    if let Ok(Some(published)) = json(client, &npm).await {
        if same_repo(&published["repository"], &repo) {
            let release: Package = serde_json::from_value(published.clone())?;
            if release.require_provider().is_err() {
                return Ok(None);
            }
            spec = package.to_owned();
            version = published["version"].as_str().unwrap_or_default().to_owned();
        }
    }
    if spec != package {
        if !dir.is_empty() {
            return Ok(None);
        }
        let entry = manifest.entry().trim_start_matches("./");
        if !entry
            .split('/')
            .all(|part| is_safe_github_segment(part) && !matches!(part, "." | ".."))
        {
            return Ok(None);
        }
        let response = client
            .head(format!("{root}{entry}"))
            .header("user-agent", "CR-BYOK")
            .send()
            .await?;
        if !response.status().is_success() {
            return Ok(None);
        }
    }
    Ok(Some(Tagged {
        repo,
        package: package.to_owned(),
        spec,
        version,
        stars: r.stargazers_count,
        description: r.description.unwrap_or_default(),
        name: pkg["magpie"]["name"]
            .as_str()
            .unwrap_or_default()
            .to_owned(),
        summary: serde_json::from_value(pkg["magpie"]["summary"].clone()).ok(),
        ..Default::default()
    }))
}

pub(super) async fn search(client: &reqwest::Client) -> (Vec<Tagged>, Option<String>) {
    let mut results = vec![];
    let mut partial = false;
    let scan = async {
        for page in 1..=10 {
            let url=format!("https://api.github.com/search/repositories?q=topic%3Amagpie-plugin+archived%3Afalse+fork%3Afalse&sort=stars&per_page=100&page={page}");
            let Some(data) = json(client, &url).await? else {
                return Ok(false);
            };
            let Search {
                items,
                total_count,
                incomplete_results,
            } = serde_json::from_value(data)?;
            partial |= incomplete_results;
            let repos = items
                .into_iter()
                .filter(|r| !r.archived && !r.fork && valid_repo(&r.full_name));
            let mut pending = stream::iter(repos.map(|r| read(client, r))).buffer_unordered(8);
            while let Some(result) = pending.next().await {
                match result {
                    Ok(Some(item)) => results.push(item),
                    Ok(None) => {}
                    Err(_) => partial = true,
                }
            }
            if page * 100 >= total_count {
                return Ok(!partial);
            }
        }
        Ok::<bool, Error>(false)
    };
    let complete = matches!(
        tokio::time::timeout(Duration::from_secs(15), scan).await,
        Ok(Ok(true))
    );
    (
        results,
        (!complete).then(|| "GitHub magpie-plugin: discovery incomplete".into()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn matches_exact_repository_and_safe_subdirectories() {
        assert!(same_repo(
            &json!({"url":"git+https://github.com/org/repo.git"}),
            "Org/Repo"
        ));
        assert!(!same_repo(
            &json!("https://github.com/other/repo"),
            "org/repo"
        ));
        assert_eq!(
            directory(&json!({"path":"./extensions/provider/package.json"})).as_deref(),
            Some("extensions/provider/")
        );
        assert!(directory(&json!({"path":"../bad"})).is_none());
    }
}
