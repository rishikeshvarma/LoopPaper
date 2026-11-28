# Setting up code signing (SignPath Foundation)

LoopPaper uses [SignPath Foundation](https://signpath.org)'s free code signing for open-source projects.
The GitHub side is already done: [`.github/workflows/release.yml`](.github/workflows/release.yml) builds every
release on GitHub's own machines and sends it to SignPath as soon as the settings below exist.
These steps need to be done by the maintainer, in a browser.

## 1. Before applying

- [ ] **Turn on two-factor authentication** on your GitHub account (Settings → Password and authentication). SignPath requires MFA for everyone on the team, on GitHub and on SignPath.
- [ ] **Publish at least one release built by the workflow.** SignPath only signs software that's already released in the form to be signed. Push a tag (`git tag v1.1.0 && git push origin v1.1.0`) and check that the release appears.
- [ ] Already in place: MIT license, public source, automated build, documentation on the website, and the [code signing policy](https://rishikeshvarma.github.io/LoopPaper/#code-signing-policy) (also in the README).

## 2. Apply

Fill in the form at **https://signpath.org/apply** with:

| Field | Value |
|---|---|
| Project | LoopPaper |
| Repository | https://github.com/rishikeshvarma/LoopPaper |
| Website / download page | https://rishikeshvarma.github.io/LoopPaper/ |
| License | MIT |
| Build system | GitHub Actions (GitHub-hosted `windows-latest` runner) |
| What gets signed | `LoopPaper.exe`, one Windows executable |

SignPath reviews applications by hand and doesn't promise a time, so expect anything from days to a few weeks.
They also check the project's reputation, and a brand-new project with few users may be asked to wait.

## 3. After approval: configure SignPath

In the SignPath web app (https://app.signpath.io):

1. **Trusted build system:** add the predefined *GitHub.com* trusted build system to the organization and link it to the project.
2. **Project:** use slug `LoopPaper`, repository URL `https://github.com/rishikeshvarma/LoopPaper`.
3. **Artifact configuration:** set this as the default. `actions/upload-artifact` delivers the exe inside a ZIP:

   ```xml
   <artifact-configuration xmlns="http://signpath.io/artifact-configuration/v1">
     <zip-file>
       <pe-file path="LoopPaper.exe">
         <authenticode-sign/>
       </pe-file>
     </zip-file>
   </artifact-configuration>
   ```

   SignPath Foundation also requires file metadata restrictions (product name `LoopPaper`, consistent product version).
   The exe's version resource already sets ProductName `LoopPaper` and ProductVersion = the `Cargo.toml` version.
4. **Signing policy:** use slug `release-signing`, with **Verify origin** turned on (required for open source), branch/tag restrictions as SignPath suggests, and yourself as the **approver**.
5. **API token:** create a token for a user with *submitter* permission on that signing policy.

## 4. Connect GitHub

Repository → Settings → Secrets and variables → Actions:

| Kind | Name | Value |
|---|---|---|
| Secret | `SIGNPATH_API_TOKEN` | the API token from step 3.5 |
| Variable | `SIGNPATH_ORGANIZATION_ID` | your SignPath organization ID |
| Variable | `SIGNPATH_PROJECT_SLUG` | `LoopPaper` |
| Variable | `SIGNPATH_SIGNING_POLICY_SLUG` | `release-signing` |

Or from a terminal: `gh secret set SIGNPATH_API_TOKEN` and `gh variable set SIGNPATH_ORGANIZATION_ID --body <id>` (and so on).

## 5. Release

1. Bump `version` in `app/Cargo.toml`, run `cargo build` once (updates `Cargo.lock`), commit.
2. `git tag v1.2.0 && git push origin main v1.2.0`
3. Approve the signing request in SignPath (you get an email). The workflow waits up to 24 hours for approval, then publishes the signed exe as the GitHub release. The website's download button always points at the latest release.
4. Once signing works, remove the "Application in progress" note from the code signing policy in `README.md` and `docs/index.html`.

Note: even signed downloads can show a SmartScreen warning at first, until the certificate builds reputation with Microsoft. That's normal and fades as more people download.
