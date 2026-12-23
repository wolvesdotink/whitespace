//! The client against the double, over a real connection.

use bytes::Bytes;
use ws_s3::testing::{ACCESS_KEY_ID, Behaviour, Double, Fault, REGION};
use ws_s3::{Bucket, Credentials, Error, Listed, MIN_PART_LEN, Operation, SettingsError};

async fn start() -> (Double, Bucket) {
    let double = Double::start().await.unwrap();
    let bucket = double.bucket().unwrap();
    (double, bucket)
}

fn listed(entries: &[(&str, u64)]) -> Vec<Listed> {
    let owned = |&(key, len): &(&str, u64)| Listed {
        key: key.to_owned(),
        len,
    };
    entries.iter().map(owned).collect()
}

#[tokio::test]
async fn an_object_is_written_read_in_parts_and_deleted() {
    let (double, bucket) = start().await;
    let text = Bytes::from_static(b"0123456789");
    // A key that needs escapes in the path and in a query.
    let key = "a/b c+1";
    bucket.put(key, text.clone()).await.unwrap();
    assert_eq!(double.objects()[key], text);
    assert_eq!(bucket.list("a/b c+").await.unwrap(), listed(&[(key, 10)]));
    assert_eq!(bucket.length(key).await, Ok(10));
    assert_eq!(bucket.get(key, 10).await, Ok(text.clone()));
    assert!(bucket.get(key, 9).await.is_err(), "more than asked for");
    assert_eq!(bucket.read(key, 8, 2).await, Ok((text.slice(8..), 10)));
    assert_eq!(bucket.read(key, 8, 3).await, Err(Error::OutOfRange));
    assert_eq!(bucket.read(key, 10, 1).await, Err(Error::OutOfRange));
    bucket.put(key, Bytes::new()).await.unwrap();
    assert_eq!(bucket.length(key).await, Ok(0));

    // Deleting what is gone is no failure.
    for _ in 0..2 {
        bucket.delete(key).await.unwrap();
    }
    assert_eq!(bucket.length(key).await, Err(Error::NoSuchKey));
}

#[tokio::test]
async fn a_new_object_replaces_none_if_the_service_knows_the_condition() {
    let (double, bucket) = start().await;
    let put = async |text| bucket.put_new("a", Bytes::from_static(text)).await;
    assert_eq!(put(b"1").await, Ok(true));
    assert_eq!(put(b"2").await, Ok(false));
    assert_eq!(double.objects()["a"], "1");
    // One try: a second would find the object of the first.
    double.fail(Operation::PutObject, Fault::DroppedAfter, 1);
    let unclear = put(b"3").await.unwrap_err();
    assert!(matches!(unclear, Error::Unreachable(..)), "{unclear}");
}

#[tokio::test]
async fn lists_hold_every_page_and_only_the_prefix() {
    let (double, bucket) = start().await;
    double.behave(Behaviour {
        page: 2,
        ..Behaviour::default()
    });
    for key in ["a/1", "a/2", "a/3", "a/4", "a/5", "b/1"] {
        double.insert(key, Bytes::from_static(b"x"));
        bucket.begin(key).await.unwrap();
    }
    let all = [("a/1", 1), ("a/2", 1), ("a/3", 1), ("a/4", 1), ("a/5", 1)];
    assert_eq!(bucket.list("a/").await.unwrap(), listed(&all));
    let unfinished = bucket.unfinished("a/").await.unwrap();
    let keys: Vec<_> = unfinished
        .iter()
        .map(|upload| upload.key.as_str())
        .collect();
    assert_eq!(keys, ["a/1", "a/2", "a/3", "a/4", "a/5"]);

    // Part of a list never passes for the whole.
    double.fail(
        Operation::ListObjectsV2,
        Fault::Text("<ListBucketResult/>"),
        1,
    );
    let endless = "<ListBucketResult><IsTruncated>true</IsTruncated>\
                   <NextContinuationToken>a</NextContinuationToken></ListBucketResult>";
    double.fail(Operation::ListObjectsV2, Fault::Text(endless), 1);
    for _ in 0..2 {
        let refused = bucket.list("a/").await;
        assert_eq!(refused, Err(Error::Malformed(Operation::ListObjectsV2)));
    }
}

#[tokio::test]
async fn a_multipart_upload_shows_its_object_at_the_end() {
    let (double, bucket) = start().await;
    let whole = Bytes::from([vec![1; MIN_PART_LEN], vec![2; 3]].concat());
    let len = u64::try_from(whole.len()).unwrap();
    let upload = bucket.begin("a").await.unwrap();
    let mut parts = Vec::new();
    for (number, part) in [
        (1, whole.slice(..MIN_PART_LEN)),
        (2, whole.slice(MIN_PART_LEN..)),
    ] {
        parts.push(bucket.send_part("a", &upload, number, part).await.unwrap());
    }
    assert!(double.objects().is_empty());
    // The bucket fails after the head of its answer, then does the work and
    // answers nothing.
    let complete = Operation::CompleteMultipartUpload;
    double.fail(complete, Fault::Error(200, "InternalError"), 1);
    double.fail(complete, Fault::DroppedAfter, 1);
    bucket.complete("a", &upload, &parts, len).await.unwrap();
    assert_eq!(double.objects()["a"], whole);
    assert!(double.uploads().is_empty());

    let upload = bucket.begin("b").await.unwrap();
    for _ in 0..2 {
        bucket.abort("b", &upload).await.unwrap();
    }
    let late = bucket.send_part("b", &upload, 1, Bytes::new()).await;
    assert_eq!(late, Err(Error::NoSuchUpload));
    let late = bucket.complete("b", &upload, &parts, len).await;
    assert_eq!(late, Err(Error::NoSuchUpload));
}

/// Two failures are tried again and a third is not. Beginning an upload is
/// tried once, because each try could leave one behind.
#[tokio::test]
async fn a_passing_failure_is_tried_again() {
    let (double, bucket) = start().await;
    double.insert("a", Bytes::from_static(b"x"));
    let get = Operation::GetObject;
    double.fail(get, Fault::Dropped, 1);
    double.fail(get, Fault::Error(503, "SlowDown"), 1);
    assert_eq!(bucket.length("a").await, Ok(1));
    double.fail(get, Fault::Error(503, "SlowDown"), 3);
    let error = bucket.length("a").await.unwrap_err();
    let text = "GetObject: the bucket is not available: status 503, code SlowDown";
    assert_eq!(error.to_string(), text);
    assert_eq!(bucket.length("a").await, Ok(1));

    double.fail(Operation::CreateMultipartUpload, Fault::DroppedAfter, 1);
    bucket.begin("a").await.unwrap_err();
    assert_eq!(double.uploads(), ["a"]);
}

/// A caller drops what it knows of a missing object. So a missing bucket, or
/// an answer that does not say what is missing, is never that.
#[tokio::test]
async fn a_missing_bucket_is_no_missing_object() {
    let (double, bucket) = start().await;
    double.insert("a", Bytes::from_static(b"x"));
    for (fault, code) in [
        (Fault::Error(404, "NoSuchBucket"), "NoSuchBucket"),
        (Fault::Error(404, "Not<b/>Found"), "none"),
    ] {
        double.fail(Operation::GetObject, fault, 1);
        double.fail(Operation::DeleteObject, fault, 1);
        for error in [
            bucket.length("a").await.unwrap_err(),
            bucket.delete("a").await.unwrap_err(),
        ] {
            let Error::Refused(_, 404, found) = &error else {
                panic!("{error}");
            };
            assert_eq!(found.as_str(), code);
        }
    }
}

#[tokio::test]
async fn a_wrong_key_is_refused_and_not_told() {
    let double = Double::start().await.unwrap();
    let keys = |secret: &str| Credentials::new(ACCESS_KEY_ID.to_owned(), secret.to_owned());
    let bucket = Bucket::new(double.url(), REGION, keys("wrong-one").unwrap()).unwrap();
    let error = bucket.list("").await.unwrap_err();
    let text = "ListObjectsV2: the bucket refused: status 403, code SignatureDoesNotMatch";
    assert_eq!(error.to_string(), text);

    let refused = |url: &str, region: &str| Bucket::new(url, region, keys("x").unwrap()).err();
    for url in [
        "http://bucket.example.org",
        "https://bucket.example.org/",
        "https://bucket.example.org/a%20b",
        "https://bucket.example.org?a=b",
        "https://me@bucket.example.org",
    ] {
        assert_eq!(refused(url, REGION), Some(SettingsError::Url), "{url}");
    }
    for region in ["", "a/b"] {
        assert_eq!(refused(double.url(), region), Some(SettingsError::Region));
    }
}

#[tokio::test]
async fn versioning_counts_also_when_it_is_suspended() {
    let (double, bucket) = start().await;
    assert_eq!(bucket.versioned().await, Ok(false));
    for status in ["Enabled", "Suspended"] {
        double.behave(Behaviour {
            versioning: Some(status),
            ..Behaviour::default()
        });
        assert_eq!(bucket.versioned().await, Ok(true), "{status}");
    }
    double.fail(
        Operation::GetBucketVersioning,
        Fault::Error(501, "NotImplemented"),
        1,
    );
    assert!(bucket.versioned().await.is_err());
}
