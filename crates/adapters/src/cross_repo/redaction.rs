use super::MAX_FIELD_BYTES;

/// Strip URI userinfo, including registry+ and git+ schemes, and scp-style Git usernames.
pub(super) fn redact(value: &str) -> String {
    if value.len() > MAX_FIELD_BYTES {
        return "[value exceeds field limit]".to_owned();
    }
    let authority = value
        .strip_prefix("//")
        .map(|tail| ("//", tail))
        .or_else(|| {
            let (scheme, tail) = value.split_once("://")?;
            Some((&value[..scheme.len() + 3], tail))
        });
    if let Some((prefix, tail)) = authority {
        let end = tail.find(['/', '?', '#', '\\']).unwrap_or(tail.len());
        if let Some((_, host)) = tail[..end].rsplit_once('@') {
            return format!("{prefix}{host}{}", &tail[end..]);
        }
    } else {
        let before_slash = value.find(['/', '\\']).unwrap_or(value.len());
        if let Some((user, _)) = value[..before_slash].rsplit_once('@')
            && !user.is_empty()
        {
            let host_path = &value[user.len() + 1..];
            if user.contains(':')
                || (host_path.contains(':') && !host_path.starts_with(['/', '\\', ':']))
            {
                return host_path.to_owned();
            }
        }
    }
    value.to_owned()
}

#[cfg(test)]
mod tests {
    use super::redact;

    #[test]
    fn strips_schemeless_userinfo() {
        assert_eq!(redact("user:fixture@host/path"), "host/path");
    }
}
