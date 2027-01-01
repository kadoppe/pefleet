"""Promptfoo reads one bounded result. Only the pilot can launch inference."""
import json
from pathlib import Path


def call_api(prompt, options, context):
    directory = Path(__file__).resolve().parent
    if prompt != "trial":
        raise ValueError("Unexpected input")
    (directory / "called").touch(exist_ok=False)
    return {"output": (directory / "response.json").read_text()}


if __name__ == "__main__":
    import sys
    import os

    trial = json.load(sys.stdin)
    if trial["provider"] != "llama-cpp" or "CI" in os.environ:
        raise ValueError("No model selected")
    import llama_cpp
    model = llama_cpp.Llama(model_path=trial["model"], n_ctx=32768, chat_format="chatml",
                            seed=17, verbose=False)
    answer = model.create_chat_completion(
        messages=[{"role": "user", "content": trial["prompt"]}],
        temperature=0, max_tokens=512, seed=17, response_format={"type": "json_object"})
    choice = answer["choices"][0]
    print(json.dumps(dict(output=choice["message"]["content"], finish=choice["finish_reason"],
                          version=llama_cpp.__version__, tokens=answer["usage"]["prompt_tokens"])))
