// SPDX-License-Identifier: Apache-2.0

use alloc::rc::Rc;
use alloc::string::ToString;
use core::cell::RefCell;

use crate::Url;
use crate::cookies::{Asker, Cookies, Jar, With, same_site, site_of};

const NOW: u64 = 1_800_000_000;

fn at(text: &str) -> Url {
    Url::parse(text).expect("an address")
}

/// What is told at `there` after `said` was heard at `here`.
fn told(here: &str, said: &[&str], there: &str) -> String {
    let mut jar = Jar::default();
    for one in said {
        jar.take(&at(here), one, NOW, false);
    }
    jar.for_scripts(&at(there), NOW)
}

#[test]
fn what_a_site_wants_remembered_is_told_where_it_said_and_nowhere_else() {
    let here = "https://www.vg.no/a/b?c";
    for (said, there, want) in [
        ("a=1", here, "a=1"),
        ("a=1", "https://vg.no/a/", ""),
        ("a=1", "https://x.www.vg.no/a/", ""),
        ("a=1; Domain=vg.no; Path=/", "https://tv.vg.no/", "a=1"),
        ("a=1; domain=.VG.no; path=/", "https://vg.no", "a=1"),
        ("a=1; Domain=vg.no; Path=/", "https://avg.no/", ""),
        ("a=1; Domain=dn.no", "https://dn.no/", ""),
        ("a=1; Domain=no", here, ""),
        // By itself it is known in the folder it was said in.
        ("a=1", "https://www.vg.no/a", "a=1"),
        ("a=1", "https://www.vg.no/ab", ""),
        ("a=1; Path=/x", "https://www.vg.no/x/y", "a=1"),
        ("a=1; Path=/x", "https://www.vg.no/xy", ""),
        ("a=1; Secure", "http://www.vg.no/a/", ""),
        ("a = b=c ; max-age=5", here, "a=b=c"),
        ("a=1; max-age=0", here, ""),
        (
            "a=1; max-age=-3; expires=Fri, 01 Jan 2100 00:00:00 GMT",
            here,
            "",
        ),
        ("a=1; expires=Thu, 01 Jan 1970 00:00:00 GMT", here, ""),
        ("a=1; expires=Wed, 15-Jan-2027 08:00:01 GMT", here, "a=1"),
        ("a=1; expires=Wed, 15-Jan-2027 07:59:59 GMT", here, ""),
        ("a=1; expires=nonsense", here, "a=1"),
        ("bare", here, "bare"),
        ("a=1; HttpOnly", here, ""),
        ("a=1; SameSite=None", here, ""),
        ("a=\u{1}", here, ""),
        ("__Host-a=1; Secure; Path=/", here, "__Host-a=1"),
        ("__Host-a=1; Secure; Path=/; Domain=vg.no", here, ""),
        ("__Secure-a=1", here, ""),
        ("", here, ""),
    ] {
        assert_eq!(told(here, &[said], there), want, "{said} at {there}");
    }
    // Where others have names, one may not speak for them all.
    for (here, domain, there) in [
        ("https://a.github.io/", "github.io", "https://b.github.io/"),
        ("https://a.co.uk/", "co.uk", "https://b.co.uk/"),
        ("http://10.0.0.1/", "0.0.1", "http://20.0.0.1/"),
    ] {
        let said = std::format!("a=1; domain={domain}; path=/");
        assert_eq!(told(here, &[&said], there), "", "{domain}");
    }
    // The same one again takes its place, and those with the longest path come first.
    let all = ["a=1; path=/", "b=2; path=/a", "a=3; path=/", "c=4; path=/"];
    assert_eq!(told(here, &all, here), "b=2; a=3; c=4");
}

#[test]
fn scripts_neither_see_nor_change_what_is_hidden_from_them() {
    let mut jar = Jar::default();
    let here = at("https://a.no/");
    jar.take(&here, "id=secret; HttpOnly", NOW, false);
    jar.take(&here, "id=mine", NOW, true);
    jar.take(&here, "x=1; HttpOnly", NOW, true);
    jar.take(&here, "y=2", NOW, true);
    assert_eq!(jar.for_scripts(&here, NOW), "y=2");
    let jar = Rc::new(RefCell::new(jar));
    let asker = Asker::Reader(None);
    let all = Cookies { jar, asker }.header(&here, "GET", NOW);
    assert_eq!(all.as_deref(), Some("id=secret; y=2"));
}

#[test]
fn nobody_is_followed_from_site_to_site() {
    let jar = Rc::new(RefCell::new(Jar::default()));
    let bank = at("https://bank.no/");
    for said in [
        "strict=1; SameSite=Strict; Secure",
        "lax=1",
        "none=1; SameSite=None; Secure",
    ] {
        jar.borrow_mut().take(&bank, said, NOW, false);
    }
    let asked = |asker: Asker, method: &str, url: &Url| {
        let jar = jar.clone();
        let said = Cookies { jar, asker }.header(url, method, NOW);
        said.unwrap_or_default()
    };
    let (evil, own) = (at("https://evil.no/"), at("https://www.bank.no/"));
    let reader = |from: &Url| Asker::Reader(Some(from.clone()));
    let all = "strict=1; lax=1; none=1";
    assert_eq!(asked(Asker::Reader(None), "GET", &bank), all);
    assert_eq!(asked(reader(&own), "POST", &bank), all);
    // A link from elsewhere is followed as one is known; a form from there is not.
    assert_eq!(asked(reader(&evil), "GET", &bank), "lax=1; none=1");
    assert_eq!(asked(reader(&evil), "POST", &bank), "none=1");
    // What a page brings in from other sites knows nothing.
    let part = |page: &Url, with| Asker::Page(page.clone(), with);
    assert_eq!(asked(part(&evil, With::Site), "GET", &bank), "");
    assert_eq!(asked(part(&own, With::Site), "GET", &bank), all);
    assert_eq!(asked(part(&own, With::Own), "GET", &bank), "");
    assert_eq!(asked(part(&bank, With::Own), "GET", &bank), all);
    assert_eq!(asked(part(&bank, With::None), "GET", &bank), "");
    // Nor may it leave anything.
    let jar = jar.clone();
    let asker = part(&evil, With::Site);
    let headers = [("Set-Cookie".to_string(), "track=1".to_string())];
    Cookies { jar, asker }.take(&bank, &headers, NOW);
    assert_eq!(asked(Asker::Reader(None), "GET", &bank), all);
}

#[test]
fn what_lasts_is_written_and_read_again() {
    let mut jar = Jar::default();
    let here = at("https://a.no/x/y");
    assert!(!jar.is_changed());
    jar.take(&here, "gone=1", NOW, false);
    assert!(
        !jar.is_changed(),
        "one that ends with the program is not written"
    );
    jar.take(&here, "a=b\tc; max-age=100; domain=a.no", NOW, false);
    jar.take(
        &here,
        "h=2; max-age=99999999999; HttpOnly; Secure; SameSite=Strict; path=/",
        NOW,
        false,
    );
    assert!(jar.is_changed());
    let text = jar.written(NOW);
    assert!(!jar.is_changed() && !text.contains("gone"));
    let mut again = Jar::read(&text, NOW);
    assert_eq!(again.written(NOW), text);
    assert_eq!(again.for_scripts(&at("https://b.a.no/x/"), NOW), "a=b c");
    assert_eq!(again.for_scripts(&here, NOW + 101), "");
    // Never longer than 400 days, whatever is said.
    assert_eq!(Jar::read(&text, NOW + 401 * 86_400), Jar::default());
    // A file that is not one gives what can be read of it.
    for broken in [
        "",
        "x",
        "\t\t\t\t\t\n",
        "a\tb\tc\td\te\tf",
        "a.no\t/\t72\t99999999999\tn\tv\n\0",
    ] {
        Jar::read(broken, NOW);
    }
    again.clear();
    assert!(again.is_changed() && again.written(NOW).is_empty());
}

#[test]
fn no_site_can_fill_the_jar_for_others() {
    let mut jar = Jar::default();
    jar.take(&at("https://a.no/"), "mine=1", NOW, false);
    for n in 0..5000 {
        let site = at(&std::format!("https://s{n}.evil.no/"));
        jar.take(&site, &std::format!("c{n}=1"), NOW, false);
    }
    assert_eq!(jar.for_scripts(&at("https://a.no/"), NOW), "mine=1");
    let long = std::format!("a={}", "x".repeat(5000));
    jar.take(&at("https://a.no/"), &long, NOW, false);
    assert_eq!(jar.for_scripts(&at("https://a.no/"), NOW), "mine=1");
}

#[test]
fn a_site_is_what_one_owner_has() {
    for (host, site) in [
        ("www.vg.no", "vg.no"),
        ("vg.no", "vg.no"),
        ("a.b.co.uk", "b.co.uk"),
        ("x.a.github.io", "a.github.io"),
        ("127.0.0.1", "127.0.0.1"),
        ("localhost", "localhost"),
        ("no", "no"),
    ] {
        assert_eq!(site_of(host), site);
    }
    assert!(!same_site(
        &at("https://a.vercel.app"),
        &at("https://b.vercel.app")
    ));
}
