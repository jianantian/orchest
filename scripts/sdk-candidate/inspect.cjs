const { approvalSession } = require(process.argv[2]);
approvalSession({ sqlitePath: process.argv[3], sessionId: "upgrade" }).then(({report}) => {
  if (!report) throw new Error("missing approval report");
  console.log(JSON.stringify(report));
});
