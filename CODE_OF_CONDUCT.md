# Code of conduct

This is a project about letting another person's program touch your files. That makes the ordinary standards —
be decent, argue about the work and not the person — necessary but not sufficient. The specific standards below are
what this project actually needs, in addition to the usual ones.

It is modelled on the [Contributor Covenant 2.1](https://www.contributor-covenant.org/version/2/1/code_of_conduct/)
and differs from it where this project's subject matter demands more.

## Scope

Every space this project owns or runs: issues, pull requests, discussions, commit messages and code review on
`goldggs/Proxtrace`, and any space where somebody is representing the project. It also covers behaviour toward the
people who *use* it — a maintainer being rude to somebody whose antivirus flagged the binary is a conduct problem, and
so is a user threatening a maintainer over a false positive.

It does not cover private disagreements between other people, and it does not cover criticism of the code, the design,
the documentation, or the security posture of this project. **Criticism is the point.** A blunt "this jail check is
wrong, here is the case that breaks it" is a contribution, not a violation, and no standard here should be read to make
somebody soften a correct finding about a security defect.

## What is expected

- **Assume the other person is trying to make the thing correct.** Most disagreements here are about an ambiguity that
  the spec did not resolve, not about competence.
- **Argue with the artifact.** Quote the line, the test, the refusal code, the spec section. "This feels unsafe" is the
  start of a conversation; "this path reaches outside the folder because `..` is resolved after the prefix check" is a
  bug report.
- **Say what you do not know.** This project's documents do that deliberately — [`docs/ADVERSARIAL-TESTING.md`](docs/ADVERSARIAL-TESTING.md)
  lists what is untested, [`docs/SECURITY.md`](docs/SECURITY.md) lists what is not defended. A contributor who writes
  "I could not get this to reproduce on Windows" is more useful than one who guesses.
- **Do not overstate security.** Not in a README, not in a release note, not in a comment, not in a talk. If a patch
  makes an attack harder, say it makes that attack harder; do not say it makes the program secure. This is the single
  most damaging thing anyone can do to this project, because the whole argument depends on the claims being true.
- **Report a vulnerability privately first.** [`SECURITY.md`](SECURITY.md) is the channel. A public issue with a working
  exploit in it takes away the time somebody needs to update.
- **Respect that the tools folder is somebody's machine.** A pull request that adds a tool, a test fixture or a script
  that reaches outside the workspace is a conduct problem in this project, not just a design one, because the next
  person to run it will be running it on their own files.

## What is not acceptable

The usual list, which needs no elaboration: harassment, personal attacks, discriminatory language or imagery, sexual
attention of any kind, deliberate intimidation, doxxing, sustained disruption, and publishing somebody's private
information.

Two that are specific to what this is:

- **Sending somebody a program and asking them to trust it.** "Just run this and tell me if it works" — where *this* is
  an unread binary, a script with an unexplained `curl | sh`, or a tool that writes outside the folder — is not
  acceptable here, because the project's whole claim is that the boundary is readable. Point at the diff, or paste the
  source.
- **Dismissing a security report because the reporter is not a security researcher.** A person who noticed that their
  record file was editable has found something real, however they phrase it.

## Reporting

If something in these spaces breaks this code, or if you are not sure whether it does:

- **For anything involving a security defect, use the private advisory** in [`SECURITY.md`](SECURITY.md). Do not open a
  public issue with the details.
- **For everything else**, open an issue titled only `conduct`, with no names and no details in the title or body, and
  ask for a private channel. That is enough to start; the substance can move somewhere private from there.
- **If the problem is with the maintainer**, say so in that issue and say that is what it is. There is one maintainer,
  so there is no internal appeal above them — see the limitation below.

Reports are read by the maintainer. They are kept private, and what happened is described to nobody else without the
reporter's agreement, except where somebody's safety requires it.

## What happens

In proportion to the behaviour, and in writing:

1. **A private word.** What the behaviour was and what is expected instead. Most things end here and stay here.
2. **A public correction**, if the behaviour was public and a public correction is what repairs it. Naming the
   behaviour, not the person's character.
3. **A pause.** No participation in the project's spaces for a stated period.
4. **A permanent end.** Reserved for harassment, a deliberate false security claim, or a repeat after a pause.

A maintainer's decision can be appealed once, by replying to the same private thread with something the first decision
did not consider. The answer may be the same answer.

## The limitation, said plainly

This project has **one maintainer**. There is no committee, no ombudsperson, and no independent appeal body, and a
document claiming otherwise would be a lie that makes the project look better organised than it is. What that means in
practice:

- A conflict involving the maintainer has no internal remedy. The honest options are to say so in public, to move the
  conversation to a space that is not this project's, or to fork — the licences allow it and [`TRADEMARK.md`](TRADEMARK.md)
  says what to call the result.
- If the project ever has more than one maintainer, this section is replaced with an actual process, in a commit, with
  the reason in [`notes/DECISION-RECORD.md`](notes/DECISION-RECORD.md).

## Attribution

Based on the Contributor Covenant, version 2.1, available at
<https://www.contributor-covenant.org/version/2/1/code_of_conduct/>, which is licensed CC BY 4.0. This version is
adapted: the emphasis on not overstating security, the rule about sending somebody a program, and the limitation above
are this project's additions.
