use std::path::Path;

pub(super) fn join_cloud_parent_dir(target_dir: &str, relative_path: &str) -> String {
    let base = target_dir.trim().trim_end_matches('/');
    let rel_parent = Path::new(relative_path.trim_start_matches('/'))
        .parent()
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .unwrap_or_default();
    let rel_parent = rel_parent.trim_matches('/');
    match (base.is_empty(), rel_parent.is_empty()) {
        (true, true) => "/".into(),
        (true, false) => format!("/{rel_parent}"),
        (false, true) => {
            if base.starts_with('/') {
                base.to_string()
            } else {
                format!("/{base}")
            }
        }
        (false, false) => {
            if base.starts_with('/') {
                format!("{base}/{rel_parent}")
            } else {
                format!("/{base}/{rel_parent}")
            }
        }
    }
}
