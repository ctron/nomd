# Deploying nomd with Ansible

This playbook runs the nomd server on a Linux host as a systemd system service, using the
binaries from the [GitHub releases](https://github.com/ctron/nomd/releases). With a domain name
it also sets up [Caddy](https://caddyserver.com) in front of it, which serves nomd over HTTPS
with a certificate from Let's Encrypt and renews it by itself.

It is the server side only: machines whose coding agents report to the server are connected
with `nomd setup` or `nomd login`, see [Connecting another machine](../../INSTALL.md#connecting-another-machine).

## Requirements

- On the control node: Ansible (ansible-core 2.15 or later). No extra collections.
- The target: Linux with systemd, x86_64 or aarch64, Python 3, `sudo` (or log in as root), and
  outbound HTTPS to GitHub.
- For HTTPS: a DNS name pointing at the host, ports 80 and 443 reachable from the internet
  (Let's Encrypt checks them), and a `caddy` package: Fedora, Debian 12+ and Ubuntu 24.04+ have
  one; on RHEL and its clones enable EPEL first.

## Usage

```sh
cd deploy/ansible
cp inventory.example.yml inventory.yml     # ignored by git
$EDITOR inventory.yml
ansible-playbook deploy.yml                # add --ask-vault-pass when using a vault
```

`ansible.cfg` picks `inventory.yml` from this directory; use `-i` for an inventory elsewhere.
The playbook is idempotent: run it again after changing a variable, or to upgrade.

A minimal inventory for a public server:

```yaml
all:
  children:
    nomd:
      hosts:
        nomd.example.com:
          ansible_user: root
          nomd_domain: nomd.example.com
          nomd_acme_email: you@example.com
          nomd_admin_user: alice
          nomd_admin_password: !vault |
            $ANSIBLE_VAULT;1.1;AES256
            ...
```

Encrypt the password with `ansible-vault encrypt_string 'the password' --name nomd_admin_password`
and paste the output. Then open `https://nomd.example.com` and log in.

## What it does

1. Creates a `nomd` system user and group.
2. Downloads the release binary for the host's architecture to `/usr/local/bin/nomd`, checked
   against the release's `SHA256SUMS`.
3. Writes `/etc/nomd/server.toml` (checked with `nomd config check` before it is installed).
4. On the first run, when there is no database yet, restores `nomd_restore_backup` if it is set,
   or else creates the initial web UI user.
5. Installs and starts `nomd.service`, running `nomd serve` as the `nomd` user, with its data
   (database and keys) in `/var/lib/nomd`.
6. With `nomd_domain`: installs Caddy, writes `/etc/caddy/Caddyfile` with the site proxying to
   nomd, and starts Caddy. nomd itself listens on `127.0.0.1:8080` only, `public_url` is
   `https://<domain>` and secure cookies are on.
7. Opens the ports in firewalld or ufw, if one of them is active: 80 and 443 with a domain,
   else the port nomd listens on.
8. Restarts nomd when the binary, config or unit changed, and waits until it answers.

## Variables

The defaults are in [`roles/nomd/defaults/main.yml`](roles/nomd/defaults/main.yml). The ones you
are most likely to set:

| Variable | Default | |
| --- | --- | --- |
| `nomd_domain` | empty | Domain to serve over HTTPS with Caddy. Empty: no proxy, plain HTTP. |
| `nomd_acme_email` | empty | Contact address for Let's Encrypt. |
| `nomd_acme_staging` | `false` | Use the Let's Encrypt staging CA (untrusted certificates, for trying things out without hitting rate limits). |
| `nomd_caddy_manage_caddyfile` | `true` | The role owns `/etc/caddy/Caddyfile`. Set to `false` to keep your own and add the site to it yourself. |
| `nomd_version` | `latest` | Release tag to install, e.g. `v0.1.0-alpha.2`. `latest` is the newest release, pre-releases included. |
| `nomd_admin_user` | `admin` | Initial user, created only when the database does not exist yet. |
| `nomd_admin_password` | empty | Its password. Empty: no user is created, see below. |
| `nomd_restore_backup` | empty | A backup file on the control node to set up the server with, see [Backup and moving a server](#backup-and-moving-a-server). |
| `nomd_backup_dir` | `backups/` next to the playbook | Where `backup.yml` stores backups. |
| `nomd_bind` | `127.0.0.1:8080` | Address nomd listens on. Without a domain, `0.0.0.0:8080` makes it reachable from other machines. |
| `nomd_public_url` | `https://<domain>`, else `http://<fqdn>:<port>` | The URL used in links and by agents. |
| `nomd_open_firewall` | `true` | Open the ports in firewalld/ufw. |
| `nomd_log_level` | `info` | `[log] level` of the server. |
| `nomd_extra_config` | empty | TOML appended to `server.toml`, for settings without a variable. |
| `nomd_systemd_hardening` | `true` | Sandboxing options in the unit; turn off where systemd cannot use namespaces (e.g. unprivileged containers). |

Without a domain, nomd speaks plain HTTP: passwords, cookies and tokens travel unencrypted. Only
do that on a network you trust.

## Users

The initial user is created by piping the password into `nomd user create`, which needs a nomd
release newer than 0.1.0-alpha.2. With older releases, leave `nomd_admin_password` empty and
create the user on the host:

```sh
sudo -u nomd nomd user create --config /etc/nomd/server.toml alice
sudo -u nomd nomd user passwd --config /etc/nomd/server.toml alice
```

The role never changes users afterwards; changing `nomd_admin_password` later has no effect.

## Operating the server

```sh
systemctl status nomd
journalctl -u nomd -f
journalctl -u caddy -f      # certificates, proxy errors
```

**Upgrading:** with `nomd_version: latest`, run the playbook again; with a pinned tag, change it
first. The binary is replaced, nomd restarted, and the database migrated when it starts.

**Backup:** see [below](#backup-and-moving-a-server).

**Uninstall:** `systemctl disable --now nomd`, then remove `/etc/systemd/system/nomd.service`,
`/usr/local/bin/nomd`, `/etc/nomd` and (with the data) `/var/lib/nomd`, and the site from the
Caddyfile.

## Backup and moving a server

```sh
ansible-playbook backup.yml
```

makes a backup with `nomd backup create` on each host and fetches it to
`backups/nomd-<host>-<date>-<time>.tar.gz` (ignored by git). nomd keeps running meanwhile. The
backup holds the database, `session.key` and `secrets.key`, which decrypts the GitHub and JIRA
tokens stored in the database: keep it as safe as the server itself, e.g. encrypted with
`ansible-vault encrypt` (the role decrypts a vaulted file when it copies it to the host).

To set up a new server with a backup, from this playbook or from a personal install
(`nomd backup create`), point `nomd_restore_backup` at it:

```yaml
        nomd.example.com:
          nomd_domain: nomd.example.com
          nomd_restore_backup: backups/nomd-old.example.com-20261207-120000.tar.gz
```

On the first run, before nomd starts, the backup is restored instead of creating the initial
user: log in with the users of the old server. The release installed must be at least as new as
the one that made the backup (the database is migrated to it). Once there is a database, the
variable has no effect, so it can stay in the inventory. Logins of browsers and machines move
along; when the server has a new address, point the machines at it with `nomd login` (or
`nomd setup`).

To replace the data of an existing server instead, on the host:

```sh
systemctl stop nomd
sudo -u nomd nomd backup restore --config /etc/nomd/server.toml --force backup.tar.gz
systemctl start nomd
```
