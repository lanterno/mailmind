// The webmail's corner of the top bar: who is signed in, and Sign out. Nothing on the desktop, where no one signs in.
import { inWebmail, type Shell } from "../lib/api/shell";

// Sign out is a form's POST carrying the page's CSRF token, since only a top-level navigation follows the server's answer
// on to the mail server's own sign-out (the page's policy lets a form go there and nowhere else).
export function SignedIn({ shell, token }: { shell: Shell | undefined; token: string }) {
  if (!inWebmail(shell) || !shell?.signed_in) return null;
  const { email } = shell.signed_in;
  return (
    <form className="signed-in" method="post" action="/auth/logout">
      <span className="who" id="signedInAs" title={`Signed in as ${email}`}>{email}</span>
      <input type="hidden" name="csrf" value={token} />
      <button className="tbtn" type="submit" id="signOutBtn">Sign out</button>
    </form>
  );
}
