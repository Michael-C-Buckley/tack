// SPDX-License-Identifier: EUPL-1.2

use std::{
    io::{
        Read as _,
        Write as _,
    },
    net::{
        TcpListener,
        TcpStream,
    },
    thread,
    time::Duration,
};

use gix_transport::client::blocking_io::http::{
    Http as _,
    PostBodyDataKind,
};

use super::{
    UreqHttp,
    auth,
};

fn read_request(stream: &mut TcpStream) -> Option<String> {
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut request = Vec::new();
    let mut buf = [0_u8; 1024];
    loop {
        let read = stream.read(&mut buf).ok()?;
        if read == 0 {
            return (!request.is_empty()).then(|| String::from_utf8_lossy(&request).into_owned());
        }
        request.extend_from_slice(&buf[..read]);
        if request.windows(4).any(|window| window == b"\r\n\r\n") {
            return Some(String::from_utf8_lossy(&request).into_owned());
        }
    }
}

fn write_response(stream: &mut TcpStream, head: &str, body: &str) {
    let response = format!(
        "HTTP/1.1 {head}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(response.as_bytes()).unwrap();
}

#[test]
fn credential_lookup_and_cache_are_scoped_to_the_repository() {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let first = format!("{origin}/first.git");
    let second = format!("{origin}/second.git");
    auth::seed_resolvable_credential(&first, "git", "first");
    auth::seed_resolvable_credential(&second, "git", "second");

    let server = thread::spawn(move || {
        let first_refs = "/first.git/info/refs?service=git-upload-pack";
        let second_refs = "/second.git/info/refs?service=git-upload-pack";
        for (path, expected_auth) in [
            (first_refs, None),
            (first_refs, Some("Basic Z2l0OmZpcnN0")),
            (second_refs, None),
            (second_refs, Some("Basic Z2l0OnNlY29uZA==")),
            ("/first.git/git-upload-pack", Some("Basic Z2l0OmZpcnN0")),
        ] {
            let (mut stream, _) = listener.accept().unwrap();
            let request = read_request(&mut stream).unwrap();
            assert_eq!(request.split_whitespace().nth(1), Some(path));
            let auth = request.lines().find_map(|line| {
                let (key, value) = line.split_once(':')?;
                key.eq_ignore_ascii_case("authorization")
                    .then(|| value.trim())
            });
            assert_eq!(auth, expected_auth);
            if expected_auth.is_some() {
                write_response(&mut stream, "200 OK", "refs");
            } else {
                write_response(
                    &mut stream,
                    "401 Unauthorized\r\nWWW-Authenticate: Basic realm=\"git\"",
                    "",
                );
            }
        }
    });

    let mut transport = UreqHttp::default();
    for repository in [&first, &second] {
        let url = format!("{repository}/info/refs?service=git-upload-pack");
        let mut response = transport.get(&url, repository, [] as [&str; 0]).unwrap();
        let mut body = String::new();
        response.body.read_to_string(&mut body).unwrap();
        assert_eq!(body, "refs");
    }
    let mut response = transport
        .post(
            &format!("{first}/git-upload-pack"),
            &first,
            [] as [&str; 0],
            PostBodyDataKind::BoundedAndFitsIntoMemory,
        )
        .unwrap();
    let mut body = String::new();
    response.body.read_to_string(&mut body).unwrap();
    assert_eq!(body, "refs");
    server.join().unwrap();
}
