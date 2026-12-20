package io.github.artcraftandroid.capcraft.engine

/**
 * Takes out what a log must not carry out of the app: credentials, private media paths and URIs,
 * home folders and e-mail addresses. Used for logs the user shares and for logs an assistant reads.
 */
internal fun redactLog(raw: String): String {
    var safe = raw
    val rules = listOf(
        // Credentials: cover Authorization headers, Bearer/Basic schemes, quoted JSON values
        // and common secret names without hiding ordinary diagnostic messages.
        Regex("""(?i)\b(?:authorization|proxy-authorization)\s*[:=]\s*(?:"[^"]*"|'[^']*'|Bearer\s+\S+|Basic\s+\S+|[^\s,;}]+)""") to "authorization: [credential redacted]",
        Regex("""(?i)\b(?:cookie|set-cookie)\s*[:=]\s*[^\r\n]+""") to "[cookie redacted]",
        Regex("""(?i)\b(?:access[_-]?token|refresh[_-]?token|id[_-]?token|token|password|passwd|client[_-]?secret|api[_-]?key|secret[_-]?key|private[_-]?key)\b\s*[:=]\s*(?:"[^"]*"|'[^']*'|[^\s,;}]+)""") to "[credential redacted]",
        // Sensitive URL parameters can appear inside otherwise useful endpoint diagnostics.
        // JWT-shaped values are credentials even when the log does not label them.
        Regex("""\beyJ[A-Za-z0-9_-]{5,}\.[A-Za-z0-9_-]{5,}\.[A-Za-z0-9_-]{5,}\b""") to "[token redacted]",
        // Content URIs and file URIs often contain provider IDs or private media names.
        Regex("""(?i)\b(?:content|file)://[^\s"'<>]+""") to "[private URI]",
        // User media locations are private; keep source/build paths such as /capcraft/... intact.
        Regex("""(?i)/(?:storage/emulated/\d+|sdcard|mnt/media_rw)/[^\s"'<>),;]+""") to "[private media path]",
        Regex("""(?i)/(?:data/user/\d+|data/user_de/\d+|data/data)/[^/\s"'<>),;]+(?:/[^\s"'<>),;]*)?""") to "[app-private path]",
        Regex("""(?:/home/|/Users/)[^/\s"'<>]+""") to "[user home]",
        // The relay and the phone's MCP access keys are 64 lowercase hex characters, and a
        // log that prints one bare has no label to catch it by.
        Regex("""\b[0-9a-f]{64}\b""") to "[key redacted]",
        // Personal contact information.
        Regex("""(?i)\b[A-Z0-9._%+-]+@[A-Z0-9.-]+\.[A-Z]{2,}\b""") to "[email]",
    )
    rules.forEach { (pattern, replacement) -> safe = pattern.replace(safe, replacement) }
    safe = Regex("""(?i)([?&](?:access[_-]?token|refresh[_-]?token|id[_-]?token|token|password|api[_-]?key|client[_-]?secret)=)[^&#\s]+""")
        .replace(safe) { match -> match.groupValues[1] + "[redacted]" }
    return safe
}
