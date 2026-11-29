# Code signing

**Status (29 Nov 2026):** SignPath Foundation declined the first application. The project is too new and doesn't yet show the public signals they look for (GitHub stars, forks, articles, community discussion). They invited a new application once LoopPaper is better known.

In the meantime, **the Microsoft Store is the signed channel** (Microsoft signs Store packages): see [STORE.md](STORE.md).
The downloadable exe on GitHub stays unsigned.

## Reapplying to SignPath later

The pipeline is still ready: [`.github/workflows/release.yml`](.github/workflows/release.yml) submits every release to SignPath as soon as these repository settings exist (Settings → Secrets and variables → Actions):

| Kind | Name | Value |
|---|---|---|
| Secret | `SIGNPATH_API_TOKEN` | API token of a SignPath user with *submitter* permission |
| Variable | `SIGNPATH_ORGANIZATION_ID` | SignPath organization ID |
| Variable | `SIGNPATH_PROJECT_SLUG` | `LoopPaper` |
| Variable | `SIGNPATH_SIGNING_POLICY_SLUG` | `release-signing` |

Before reapplying at https://signpath.org/apply:

- Collect evidence of use: stars, forks, download counts from the releases page, posts or videos that mention LoopPaper.
- Add back a "Code signing policy" section to the README and website with SignPath's required attribution, team roles and privacy statement (see their [terms](https://signpath.org/terms)).
- Make sure every team member has two-factor authentication on GitHub.

After approval, set up in SignPath: the *GitHub.com* trusted build system, project `LoopPaper`, this artifact configuration, and a signing policy `release-signing` with **Verify origin** on:

```xml
<artifact-configuration xmlns="http://signpath.io/artifact-configuration/v1">
  <zip-file>
    <pe-file path="LoopPaper.exe">
      <authenticode-sign/>
    </pe-file>
  </zip-file>
</artifact-configuration>
```
