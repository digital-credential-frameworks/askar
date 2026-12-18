//! Check that new database credentials are used for new connections only.

#![cfg(feature = "pg_test")]

use askar_storage::{
    future::block_on, generate_raw_store_key, Backend, BackendSession, ErrorKind, ManageBackend,
    StoreKeyMethod,
};
use sqlx::{Connection, Executor, PgConnection};

#[test]
fn set_database_password() {
    block_on(async move {
        let pg_url = std::env::var("POSTGRES_URL").expect("'POSTGRES_URL' must be defined");
        let mut url = url::Url::parse(&pg_url).unwrap();
        let password = url.password().unwrap_or("").to_owned();
        url.set_path("/test-db-password");
        // the schema checks that the other connect options are kept
        url.set_query(Some("max_connections=2&schema=test_db_password"));
        let key = generate_raw_store_key(None).unwrap();
        let db = url
            .as_str()
            .provision_backend(StoreKeyMethod::RawKey, key.as_ref(), None, true)
            .await
            .expect("Error provisioning store");

        // holds a connection, so the next session has to open a new one
        let mut held = db.session(None, false).unwrap();
        held.ping().await.expect("Error starting session");

        db.set_database_password("wrong-password").unwrap();
        let mut sess = db.session(None, false).unwrap();
        let err = sess
            .ping()
            .await
            .expect_err("expected the wrong password to be rejected");
        assert_eq!(err.kind(), ErrorKind::Unauthorized);
        held.ping()
            .await
            .expect("open connection must keep working");

        db.set_database_password(&password).unwrap();
        let mut sess = db.session(None, false).unwrap();
        sess.ping()
            .await
            .expect("Error connecting with new password");
        sess.close(false).await.unwrap();
        held.close(false).await.unwrap();
        db.close().await.unwrap();
    });
}

#[test]
fn open_with_wrong_password() {
    block_on(async move {
        let pg_url = std::env::var("POSTGRES_URL").expect("'POSTGRES_URL' must be defined");
        let mut url = url::Url::parse(&pg_url).unwrap();
        url.set_path("/test-db-wrong-password");
        let key = generate_raw_store_key(None).unwrap();
        url.as_str()
            .provision_backend(StoreKeyMethod::RawKey, key.as_ref(), None, true)
            .await
            .expect("Error provisioning store")
            .close()
            .await
            .unwrap();

        url.set_password(Some("wrong-password")).unwrap();
        let err = url
            .as_str()
            .open_backend(Some(StoreKeyMethod::RawKey), key.as_ref(), None)
            .await
            .expect_err("expected the wrong password to be rejected");
        assert_eq!(err.kind(), ErrorKind::Unauthorized);
        let err = url
            .as_str()
            .provision_backend(StoreKeyMethod::RawKey, key.as_ref(), None, false)
            .await
            .expect_err("expected the wrong password to be rejected");
        assert_eq!(err.kind(), ErrorKind::Unauthorized);
    });
}

#[test]
fn set_database_credentials() {
    block_on(async move {
        let pg_url = std::env::var("POSTGRES_URL").expect("'POSTGRES_URL' must be defined");
        let mut url = url::Url::parse(&pg_url).unwrap();
        url.set_path("/test-db-credentials");
        // without a schema, the tables are in a schema named after the user that provisioned them
        url.set_query(Some("max_connections=3&schema=test_db_credentials"));
        let key = generate_raw_store_key(None).unwrap();
        let db = url
            .as_str()
            .provision_backend(StoreKeyMethod::RawKey, key.as_ref(), None, true)
            .await
            .expect("Error provisioning store");

        url.set_query(None);
        let mut admin = PgConnection::connect(url.as_str()).await.unwrap();
        // a member of the store owner, so it can use the store tables
        admin
            .execute(sqlx::AssertSqlSafe(format!(
                "DROP ROLE IF EXISTS askar_test_user;
                CREATE ROLE askar_test_user LOGIN PASSWORD 'test-password' IN ROLE \"{}\"",
                url.username()
            )))
            .await
            .unwrap();

        // holds a connection, so the next session has to open a new one
        let mut held = db.session(None, false).unwrap();
        held.ping().await.expect("Error starting session");

        db.set_database_credentials("askar_test_user", "test-password")
            .unwrap();
        let mut sess = db.session(None, false).unwrap();
        assert_eq!(sess.count(None, None, None).await.unwrap(), 0);
        let connections: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM pg_stat_activity
            WHERE datname = 'test-db-credentials' AND usename = 'askar_test_user'",
        )
        .fetch_one(&mut admin)
        .await
        .unwrap();
        assert_eq!(connections, 1);

        // the open sessions hold their connections, so each session below opens a new one
        db.set_database_credentials("askar_test_user", "wrong-password")
            .unwrap();
        let err = db
            .session(None, false)
            .unwrap()
            .ping()
            .await
            .expect_err("expected the wrong password to be rejected");
        assert_eq!(err.kind(), ErrorKind::Unauthorized);
        db.set_database_credentials("unknown_user", "test-password")
            .unwrap();
        let err = db
            .session(None, false)
            .unwrap()
            .ping()
            .await
            .expect_err("expected the unknown user to be rejected");
        assert_eq!(err.kind(), ErrorKind::Unauthorized);

        sess.close(false).await.unwrap();
        held.close(false).await.unwrap();
        db.close().await.unwrap();
        admin.execute("DROP ROLE askar_test_user").await.unwrap();
        admin.close().await.unwrap();
    });
}
