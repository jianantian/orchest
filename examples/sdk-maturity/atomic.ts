import { complete, ProviderError } from "orchest-sdk";

async function main(apiUrl: string, cases: string[]) {
  for (const user of cases) {
    try {
      const raw = await complete({
        model: "deepseek/deepseek-flash", apiUrl, apiKey: "loopback", user, jsonMode: true,
      });
      const route: unknown = JSON.parse(raw).route;
      console.log(JSON.stringify([user, "ok", route === "review" ? route : null]));
    } catch (error) {
      if (!(error instanceof ProviderError)) throw error;
      console.log(JSON.stringify([user, error.code, null]));
    }
  }
}

main(process.argv[2], process.argv.slice(3)).catch(error => {
  console.error(error);
  process.exitCode = 1;
});
