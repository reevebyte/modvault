export const GITHUB_REPO = "reevebyte/modvault";
export const GITHUB_REPO_URL = `https://github.com/${GITHUB_REPO}`;
export const GITHUB_RELEASES_URL = `${GITHUB_REPO_URL}/releases`;

export function isGitHubReleaseConfigured(): boolean {
  return !GITHUB_REPO.includes("YOUR_GITHUB_USERNAME");
}
