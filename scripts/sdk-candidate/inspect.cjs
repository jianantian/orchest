const { approvalSession, readResults } = require(process.argv[2]);
const session = { sqlitePath: process.argv[3], sessionId: "upgrade" };
async function inspect() {
  const { report } = await approvalSession(session);
  if (!report) throw new Error("missing approval report");
  const page = await readResults(session, { address: report.approvals[0].key.address });
  if (page.kind !== "page") throw new Error(page.error);
  console.log(JSON.stringify({ report, page }));
}
inspect().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
