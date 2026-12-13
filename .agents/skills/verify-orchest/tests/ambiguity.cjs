const { generate, ProviderError } = require("orchest-sdk");

async function run() {
  for (const input of JSON.parse(process.env.CASES)) {
    try {
      const { assets } = await generate(input);
      console.log(JSON.stringify({ assets }));
    } catch (error) {
      if (!(error instanceof ProviderError)) throw error;
      const { code, provider, model, diagnosticMetadata, message } = error;
      console.log(JSON.stringify({ code, provider: provider ?? null, model: model ?? null,
        metadata: diagnosticMetadata ?? null, message }));
    }
  }
}

run().catch(error => { console.error(error); process.exitCode = 1; });
