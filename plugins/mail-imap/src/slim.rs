//! What is left of a mail body once quoted replies, forwarded header blocks and the
//! signature are gone. Pure, so it is tested on its own.

/// Labels that open a quoted header block (`From: … / Sent: … / To: …`).
const FROM_LABELS: [&str; 6] = ["From:", "发件人:", "發件人:", "寄件者:", "差出人:", "送信者:"];
/// Labels that follow the sender line in such a block.
const BLOCK_LABELS: [&str; 18] = [
    "Sent:", "Date:", "To:", "Subject:", "Cc:", "发送时间:", "时间:", "日期:", "收件人:", "主题:",
    "寄件日期:", "收件者:", "主旨:", "送信日時:", "日時:", "宛先:", "件名:", "Sent at:",
];

/// Slims a mail body: drops lines quoted with `>`, cuts at the first reply attribution
/// or forwarded header block and at the signature delimiter, collapses blank lines and
/// keeps at most `max_chars` characters.
pub fn slim(text: &str, max_chars: usize) -> String {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let lines: Vec<&str> = text.lines().collect();
    let mut kept: Vec<&str> = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        if starts_quote(&lines, i) || is_signature(line) {
            break;
        }
        if line.trim_start().starts_with('>') {
            continue;
        }
        kept.push(line.trim_end());
    }

    let mut out = String::new();
    let mut blank = false;
    for line in kept {
        if line.trim().is_empty() {
            blank = !out.is_empty();
            continue;
        }
        if blank {
            out.push_str("\n\n");
        } else if !out.is_empty() {
            out.push('\n');
        }
        blank = false;
        out.push_str(line);
    }
    match out.char_indices().nth(max_chars) {
        Some((cut, _)) => out[..cut].trim_end().to_string(),
        None => out,
    }
}

fn is_signature(line: &str) -> bool {
    line == "-- " || line == "--" || line == "—— "
}

/// Normalises full-width colons so one label list serves every language.
fn norm(line: &str) -> String {
    line.trim().replace('：', ":")
}

fn starts_quote(lines: &[&str], i: usize) -> bool {
    let line = norm(lines[i]);
    if line.is_empty() {
        return false;
    }
    let next = lines.get(i + 1).map(|l| norm(l)).unwrap_or_default();

    // -----Original Message----- and its translations.
    if line.starts_with("---") {
        let inner = line.trim_matches(|c: char| c == '-' || c.is_whitespace()).to_lowercase();
        if ["original message", "原始邮件", "原始郵件", "元のメッセージ", "forwarded message", "转发的邮件"]
            .iter()
            .any(|m| inner == *m)
        {
            return true;
        }
    }
    // On Mon, 1 Jan 2024, Ann <ann@example.com> wrote:   (sometimes wrapped over two lines)
    if line.starts_with("On ")
        && (line.ends_with("wrote:") || (!next.is_empty() && next.ends_with("wrote:") && line.len() < 200))
    {
        return true;
    }
    // 在 2024年1月1日 10:00，张三 <zhang@example.com> 写道:
    if line.starts_with('在') && (line.ends_with("写道:") || line.ends_with("寫道:")) {
        return true;
    }
    // 2024/01/01 10:00、山田太郎 <taro@example.jp> のメール:
    // 2024年1月1日(月) 10:00 山田太郎 <taro@example.jp>さんは書きました:
    if line.ends_with("のメール:") || line.ends_with("書きました:") {
        return true;
    }
    // A forwarded or quoted header block: a sender line followed by date / to / subject.
    if FROM_LABELS.iter().any(|l| line.starts_with(l)) {
        return lines
            .iter()
            .skip(i + 1)
            .take(4)
            .map(|l| norm(l))
            .any(|l| BLOCK_LABELS.iter().any(|b| l.starts_with(b)));
    }
    false
}

#[cfg(test)]
mod tests {
    use super::slim;

    #[test]
    fn english_reply_chain_and_signature_are_removed() {
        let body = "Hi Ann,\r\n\r\nThe lease is fine, let's sign Friday.\r\n\r\n\r\n\r\nBest,\r\nBob\r\n-- \r\nBob Smith | Landlord\r\n\r\nOn Mon, 1 Jan 2024 at 10:00, Ann <ann@example.com> wrote:\r\n> Is the lease ok?\r\n";
        assert_eq!(
            slim(body, 6000),
            "Hi Ann,\n\nThe lease is fine, let's sign Friday.\n\nBest,\nBob"
        );
    }

    #[test]
    fn english_wrapped_attribution_and_outlook_blocks() {
        let wrapped = "Sounds good.\n\nOn Mon, Jan 1, 2024 at 10:00 AM Ann Lee <\nann@example.com> wrote:\n> old\n";
        assert_eq!(slim(wrapped, 6000), "Sounds good.");

        let outlook = "Approved.\n\n-----Original Message-----\nFrom: Ann\nSent: Monday\nSubject: budget\n\nplease approve";
        assert_eq!(slim(outlook, 6000), "Approved.");

        let block = "See below.\n\nFrom: Ann Lee <ann@example.com>\nSent: Monday, January 1, 2024 10:00\nTo: Bob\nSubject: budget\n\nold text";
        assert_eq!(slim(block, 6000), "See below.");

        // "From:" inside a sentence that is not a header block stays.
        assert_eq!(slim("From: the start, it worked.\nThanks", 6000), "From: the start, it worked.\nThanks");
    }

    #[test]
    fn inline_quotes_are_dropped_and_answers_kept() {
        let body = "> Can you come?\nYes.\n> At 3?\nNo, at 4.";
        assert_eq!(slim(body, 6000), "Yes.\nNo, at 4.");
    }

    #[test]
    fn chinese_reply_forms_are_removed() {
        let body = "张三你好：\n\n续约的事情没问题，周五签。\n\n李四\n\n在 2024年1月1日 10:00，张三 <zhang@example.com> 写道：\n> 续约可以吗？\n";
        assert_eq!(slim(body, 6000), "张三你好：\n\n续约的事情没问题，周五签。\n\n李四");

        let outlook = "已收到，谢谢。\n\n发件人：张三 <zhang@example.com>\n发送时间：2024年1月1日 10:00\n收件人：李四\n主题：合同\n\n请查收附件。";
        assert_eq!(slim(outlook, 6000), "已收到，谢谢。");

        let original = "好的。\n\n-----原始邮件-----\n发件人: 张三\n";
        assert_eq!(slim(original, 6000), "好的。");
    }

    #[test]
    fn japanese_reply_forms_are_removed() {
        let body = "山田様\n\n承知しました。金曜日に伺います。\n\n佐藤\n\n2024/01/01 10:00、山田太郎 <taro@example.jp> のメール:\n> ご都合はいかがですか。\n";
        assert_eq!(slim(body, 6000), "山田様\n\n承知しました。金曜日に伺います。\n\n佐藤");

        let outlook = "確認しました。\n\n差出人: 山田太郎 <taro@example.jp>\n送信日時: 2024年1月1日 10:00\n宛先: 佐藤\n件名: 契約\n\n添付をご確認ください。";
        assert_eq!(slim(outlook, 6000), "確認しました。");

        let gmail = "了解です。\n\n2024年1月1日(月) 10:00 山田太郎 <taro@example.jp>さんは書きました:\n> 例の件\n";
        assert_eq!(slim(gmail, 6000), "了解です。");
    }

    #[test]
    fn long_text_is_cut_by_characters() {
        assert_eq!(slim("续约没问题续约没问题", 4), "续约没问");
        assert_eq!(slim("a\n\n\n\nb", 6000), "a\n\nb");
        assert_eq!(slim("\n\n  \nhello\n\n", 6000), "hello");
    }
}
