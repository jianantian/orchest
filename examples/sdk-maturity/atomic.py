"""The SDK checks the JSON object. This consumer allows one destination."""
import json
import sys

from orchest import ModelError, complete


def classify(url, case):
    try:
        raw = complete(
            model="deepseek/deepseek-flash",
            user=case,
            json_mode=True,
            api_url=url,
            api_key="loopback",
        )
    except ModelError as error:
        return error.code, None
    route = json.loads(raw).get("route")
    return "ok", route if route == "review" else None


if __name__ == "__main__":
    for name in sys.argv[2:]:
        print(json.dumps([name, *classify(sys.argv[1], name)]))
