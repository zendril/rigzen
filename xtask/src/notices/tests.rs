use super::*;

fn package(name: &str, license: &str) -> Package {
    Package {
        id: name.into(),
        name: name.into(),
        version: "0.19.0".into(),
        license: Some(license.into()),
        repository: None,
        source: Some(REGISTRY.into()),
        manifest_path: "Cargo.toml".into(),
        license_file: None,
    }
}

#[test]
fn only_reviewed_git_source_and_license_are_accepted() -> Result<()> {
    let mut p = package("cpal", "Apache-2.0");
    p.source = Some(format!("git+{CPAL}?rev={CPAL_REV}#{CPAL_REV}"));
    assert_eq!(source_url(&p)?, format!("{CPAL}/tree/{CPAL_REV}"));
    p.version = "0.19.1".into();
    assert!(source_url(&p).is_err());
    p.version = "0.19.0".into();
    p.license = Some("MIT".into());
    assert!(source_url(&p).is_err());
    p.license = Some("Apache-2.0".into());
    p.source = Some(format!("git+{CPAL}?rev={CPAL_REV}#changed"));
    assert!(source_url(&p).is_err());
    Ok(())
}

#[test]
fn vendored_notices_require_exact_crate_and_revision() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    for (name, repo, rev, spdx, text) in [
        (
            "dasp_frame",
            "rustaudio/dasp.git",
            "221b81038c528bf3fc364a8ab5cc4b2e52f7dbfc",
            "MIT OR Apache-2.0",
            DASP,
        ),
        (
            "dasp_sample",
            "rustaudio/sample.git",
            "97c3bb9b2363c0b46ac1633858bf1054fd02a980",
            "MIT OR Apache-2.0",
            DASP,
        ),
        (
            "iced-x86",
            "icedland/iced",
            "cae65b1e90451f22c65f580d4acc752c8a486754",
            "MIT",
            ICED,
        ),
    ] {
        let mut p = package(name, spdx);
        p.repository = Some(format!("https://github.com/{repo}"));
        let path = tmp.path().join(".cargo_vcs_info.json");
        fs::write(&path, serde_json::json!({"git":{"sha1":rev}}).to_string())?;
        assert_eq!(upstream(&p, tmp.path())?[0].1, text);
        p.name = "unrelated".into();
        assert!(upstream(&p, tmp.path()).is_err());
        p.name = name.into();
        fs::write(&path, r#"{"git":{"sha1":"other"}}"#)?;
        assert!(upstream(&p, tmp.path()).is_err());
    }
    Ok(())
}

#[test]
fn only_rigzen_normal_and_build_dependencies_ship() -> Result<()> {
    let node = |name: &str, links: &[(&str, &str)]| Node {
        id: name.into(),
        deps: links
            .iter()
            .map(|&(id, kind)| Dependency {
                pkg: id.into(),
                dep_kinds: vec![Kind {
                    kind: (kind != "normal").then(|| kind.into()),
                }],
            })
            .collect(),
    };
    let graph = Metadata {
        packages: [
            "rigzen", "core", "xtask", "compiler", "app", "archive", "test",
        ]
        .map(|n| package(n, "MIT"))
        .into(),
        workspace_members: ["rigzen".into(), "xtask".into(), "core".into()].into(),
        resolve: Resolve {
            nodes: vec![
                node(
                    "rigzen",
                    &[("core", "normal"), ("compiler", "build"), ("test", "dev")],
                ),
                node("core", &[("app", "normal")]),
                node("xtask", &[("archive", "normal")]),
                node("compiler", &[]),
                node("app", &[]),
            ],
        },
    };
    let names: Vec<_> = dependencies(graph)?.into_iter().map(|p| p.name).collect();
    assert_eq!(names, ["app", "compiler"]);
    Ok(())
}
