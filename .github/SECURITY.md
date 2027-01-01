# Security policy

## Reporting a vulnerability

Email **faithfulojebiyi@gmail.com**. Please do not open public issues for security reports. Include reproduction steps and, if possible, a proof of concept.

Only the newest release gets security fixes.

## What Rhema protects, and how

- **Keys and codes.** The Deepgram key and the access code for remote control are kept in the
  computer's own password store, not in Rhema's files or logs.
- **Downloads.** Bibles, hymnals and the files for finding paraphrases come over `https`, and each one
  is checked against its listed SHA-256 before it is used.
- **Updates.** Rhema only installs a version signed with the project's Ed25519 key, never an older one,
  and only when the operator clicks **Update**. The private half of the key is a secret of this
  repository that only the last step of a release can read.
- **Remote control.** It is off until it is turned on, and answers only this computer unless the
  operator allows the network. Commands are not encrypted on the way, so use a network you trust.

Releases are not yet signed with an Apple or Microsoft certificate. `SHA256SUMS.txt` in each release
lists what the files should be.
