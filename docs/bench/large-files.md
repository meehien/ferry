# Large files over several connections

Speeds in MiB/s for one file of random data. The time for the first login is not included, and the checksum of every copy was compared with the source. "1" is one SSH connection and "4" is the default of up to 4 connections.

## Loopback, no shaping (1 GiB)

The processor is the limit here.

| Engine and protocol | upload, 1 | upload, 4 | download, 1 | download, 4 |
|---|---|---|---|---|
| OpenSSH, SFTP | 870 | 1261 | 614 | 1416 |
| OpenSSH, SCP | 568 | 1165 | 555 | 1333 |
| built-in, SFTP | 768 | 1341 | 608 | 1634 |
| built-in, SCP | 699 | 1326 | 441 | 1525 |
| `scp` | 675 | | 563 | |

## 2.5 Gbit/s, 1 ms round trip

All the combinations reach 257 to 280 with 1 and with 4 connections, which is the speed of the link. Before the window of the built-in SSH was set to 4 MiB its downloads had 117 (SFTP) and 176 (SCP), because the server fills a whole window before it sends.

## 1 Gbit/s, 50 ms round trip

| File | connections | upload | download |
|---|---|---|---|
| 300 MiB | 1 | 34 to 47 | 34 to 47 |
| 300 MiB | 4 | 56 to 61 | 56 to 61 (one run had 27) |
| 1000 MiB | 4 | 70 to 85 | 60 to 74 |
| 1000 MiB | 8 | 76 to 89 | 62 to 81 |

One connection is limited by the send buffer of the server. The first seconds are slow because each connection has to find its speed, so longer files reach more.

## A server with a slow processor (1200 MiB)

The processor of the server is 76 to 92 % busy with 4 connections, so it is the limit. OpenSSH uploads over SFTP are slower with 4 connections here.

| Engine and protocol | upload, 1 | upload, 4 | download, 1 | download, 4 |
|---|---|---|---|---|
| OpenSSH, SFTP | 128 | 102 to 114 | 80 | 114 |
| OpenSSH, SCP | 97 | 130 | 77 | 136 |
| built-in, SFTP | 119 | 153 | 90 | 122 |
| built-in, SCP | 123 | 169 | 83 | 110 |

With `Ciphers aes128-gcm@openssh.com` the same server has 123 to 189 for uploads and 128 to 144 for downloads with 4 connections. The default order of the ciphers was not changed, because AES is slower than ChaCha20 on processors without AES instructions.
