# Askar Storage

Each database backend will have subtly different schemas, so this document describes only the general principles of the backing storage.

Encryption and decryption are performed by the Askar library, not by any database APIs, such that security issues in the database will not jeopardize any sensitive data.

## Configuration

Each database contains a key-value table for configuration. There are currently three entries:

- The `default_profile` entry contains the name of the default profile to open. Alternative profile names can be specified when connecting to an existing store.

- The `version` entry defines the version of the database schema in order to facilitate upgrades.

- The `key` entry contains metadata about the store key. This may be used as a hint for deriving the key used to decrypt each profile key. Three types of store keys are currently supported:

  - `raw` indicates that the store key is a random byte string provided when the store was provisioned. The key itself is not stored in the database.

  - `kdf:argon2i` indicates that the store key is derived from a passphrase using the Argon2i key derivation function. This method is CPU intensive and protects against brute force attempts at guessing the passphrase. The key metadata includes a hex-encoded random salt value used in the key derivation, for example `kdf:argon2i:13:mod?salt=a553cfb9c558b5c11c78efcfa06f3e29`.

  - `none` indicates that no store key is used. This key type should be used only for testing and inspecting profile contents without encryption.

  Each store provides a method for rekeying which re-encrypts the profile keys under the new key before updating the store key metadata.

## Profiles

The profiles table contains details of the profiles created within this store, which can be used to create separation between multiple sets of data. Each store is created with a single default profile.

Each profile has a name, an ID, and a profile key. The profile key is encrypted using the store key, and is used to encrypt any related items.

### Profile key

Profile keys are encoded in CBOR and contain a set of keys used for encrypting items in the store. There are four ChaCha20Poly1305 keys (category key, name key, tag name key, tag value key) and two HMAC keys (items HMAC key, tags HMAC key).

## Items

Items are stored with the following properties:

- ID: a database-specific ID used for referencing
- Profile ID: the identifier for the associated profile
- Kind: one of KMS (1) or Item (2), used to distinguish key material and other KMS data from user-created item records
- Category: an encrypted UTF-8 string value
- Name: an encrypted UTF-8 string value
- Value: an encrypted UTF-8 string value
- Expiry Time: a datetime value used to filter expired records

### Item tags

Each item may have a set of encrypted or unencrypted tags associated with it.

Tags consist of a name and value, represented as encrypted UTF-8 string values.

## Item encryption

The item encryption process is as follows:

For each of the item category and name, calculate the SHA-256 HMAC value of the plaintext using the item HMAC key. Take the first 12 bytes as the nonce value, and encrypt the value using the associated ChaCha20Poly1305 key (category key or name key). This produces a consistent encrypted value (nonce + ciphertext + 16-byte AEAD tag), allowing filtering for known category and name values.

For encrypting the item value, first the value key is derived. Using the item HMAC key, calculate `HMAC-SHA-256(u_int32(len(category)) || category || u_int32(len(name)) || name)`, producing 32 bytes of output. Generate a random nonce value, and using the HMAC output value as a ChaCha20Poly1305 key, encrypt the value, prepending the random nonce.

Finally, the item tags are encrypted. All tag names are encrypted as searchable values in the same manner and the item category and name, using the tag name key and tag HMAC key. For encrypted tags, the value is encrypted in the same manner, using the tag value key and tag HMAC key.

## Database Connection Pooling for Improved Performance and Scalability

Managing database connections efficiently is crucial for optimizing performance, especially in projects like Aries Askar that rely on Postgres. Connection pooling tools like [pgBouncer](https://www.pgbouncer.org/) or AWS' [RDS Proxy](https://aws.amazon.com/rds/proxy/) can significantly enhance the performance of your Postgres database.

### Understanding Connection Pooling

Connection pooling involves overseeing a pool of established database connections that applications can reuse. Instead of initiating a new database connection every time an application interacts with the database, a connection pool maintains a set of pre-established connections, enabling faster access and reducing the overhead of creating new connections.

Though Aries Askar, via the [SQLx](https://github.com/launchbadge/sqlx) library, internally manages connection pooling, running multiple replicas of the same application results in each replica maintaining its individual connection pool. This can lead to a substantial number of connections to the database, potentially causing performance issues. Tools like pgBouncer or AWS RDS Proxy can effectively manage connections, reducing the database connections and enhancing performance.

### pgBouncer

[pgBouncer](https://www.pgbouncer.org/) is a lightweight connection pooler for PostgreSQL databases. It acts as an intermediary between the application and the database, proficiently managing connections and alleviating the workload on the database server. By pooling connections and managing them efficiently, pgBouncer improves performance by mitigating connection overhead and resource consumption.

To implement pgBouncer with Aries Askar, follow these steps:

1. Install and configure pgBouncer as per the official documentation and your specific requirements.
2. Update the application's database configuration to point to the pgBouncer endpoint.
3. Monitor and fine-tune pgBouncer settings to optimize performance based on your workload demands.

### AWS RDS Proxy

For users of Amazon Web Services (AWS), [RDS Proxy](https://aws.amazon.com/rds/proxy/) provides a managed database proxy service that enhances scalability, availability, and security of database connections. RDS Proxy efficiently manages database connections, transferring the burden of connection management from the database instance to the proxy service.

To leverage AWS RDS Proxy in the Aries Askar project:

1. Set up an RDS Proxy for your Postgres database using the AWS Management Console or AWS CLI. ([Using Amazon RDS Proxy](https://docs.aws.amazon.com/AmazonRDS/latest/UserGuide/rds-proxy.html))
2. Update the application's database connection configuration to point to the RDS Proxy endpoint.
3. Configure and fine-tune RDS Proxy settings based on your application's requirements and performance metrics.

### Rotating database credentials

Askar logs in every new connection in its pool with the username and password from the store URI. When the database credentials change, open connections keep working and new ones fail with an `Unauthorized` error (code 9). To update an open store, call `set_database_password` with a new password, such as an IAM token, or `set_database_credentials` with a new username and password. Both apply to new connections only and keep the other options from the store URI. SQLite stores return `Unsupported`.

On AWS, IAM authentication and alternating users rotation avoid downtime. With single user rotation, new connections can fail for a short time during each rotation. RDS Proxy [doesn't support alternating users](https://docs.aws.amazon.com/secretsmanager/latest/userguide/rotate-secrets_turn-on-for-db.html), so behind RDS Proxy use IAM authentication end to end.

#### AWS IAM authentication

The password is an IAM token that expires after 15 minutes. Generate a new token and call `set_database_password` before the current one expires. With RDS Proxy and [end-to-end IAM authentication](https://docs.aws.amazon.com/AmazonRDS/latest/UserGuide/rds-proxy-iam-setup.html), generate the token for the proxy endpoint.

For PostgreSQL, a user with the `rds_iam` role can only log in with IAM. Give IAM authentication its own user, or move all clients of that user at once.

#### AWS Secrets Manager

Read the secret when you open the store. When a new connection fails with `Unauthorized`, read the secret again, set the credentials and retry, after a short delay if the secret still has the old ones. Stop after a few retries, because `Unauthorized` also covers `pg_hba.conf` rejections that new credentials don't fix.

With single user rotation, call `set_database_password`. With [alternating users rotation](https://docs.aws.amazon.com/secretsmanager/latest/userguide/rotation-strategy.html), the secret switches between `<user>` and `<user>_clone`, and both stay valid after a rotation. Call `set_database_credentials` with the username and password from the same read of the secret.

The clone is a member of `<user>`. It can use what `<user>` owns, but `<user>` can't use what the clone creates, and the clone can't create databases. This needs two steps:

1. Provision stores only while the secret holds `<user>`, because the provisioning user owns the store. With one store for all profiles, that's only the first start. With a database per store, such as one per tenant, new stores can't be created while the secret holds the clone.
2. Let the clone find the tables. Askar 0.3.0 and later create them in a schema named after the provisioning user, which the clone doesn't search. Its new connections then fail with `relation "items" does not exist`, and `provision` as the clone silently creates a second, empty store. Fix it once, in one of two ways:

   - As `<user>`, set the search path of each store database:

     ```sql
     ALTER DATABASE "<database>" SET search_path = "<user>", public;
     ```

   - As the master user, before the first rotation, make the clone switch to `<user>` at every login. This covers all databases, and makes everything the clone creates belong to `<user>`, such as tables from the application's migrations. If rotation already created the clone, run only the last statement.

     ```sql
     CREATE ROLE "<user>_clone" LOGIN;
     GRANT "<user>" TO "<user>_clone";
     ALTER ROLE "<user>_clone" SET role = "<user>";
     ```

   Stores provisioned before Askar 0.3.0 have their tables in `public` and need neither. `SELECT table_schema FROM information_schema.tables WHERE table_name = 'config'` shows where they are. The `schema` option in the store URI also sets the search path, but as a startup parameter, which RDS Proxy refuses, and PgBouncer too unless it [tracks](https://www.pgbouncer.org/config.html#track_extra_parameters) `search_path`.

#### PgBouncer

PgBouncer checks clients and logs in to Postgres with the passwords in its `auth_file`. Update the file on every rotation, with both users for alternating users. Its `auth_query` alternative doesn't work on RDS, which blocks reading `pg_authid`.

### Case Study: AWS RDS Proxy Performance Improvement

Refer to [digital-credential-frameworks/askar#195](https://github.com/digital-credential-frameworks/askar/issues/195) for in-depth insights and experiences on how AWS RDS Proxy contributed to enhancing database performance within the Aries Askar project. This issue contains valuable information, use cases, and considerations when implementing RDS Proxy.
