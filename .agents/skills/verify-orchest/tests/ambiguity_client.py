import asyncio
import json
import os

from orchest import ModelError, generate


async def main():
    for case in json.loads(os.environ["CASES"]):
        case["api_key"] = case.pop("apiKey")
        case["api_url"] = case.pop("apiUrl")
        try:
            result = await generate(**case)
            row = dict(assets=result["assets"])
        except ModelError as error:
            row = dict(code=error.code, provider=error.provider, model=error.model,
                       metadata=error.diagnostic_metadata, message=str(error))
        print(json.dumps(row))


asyncio.run(main())
