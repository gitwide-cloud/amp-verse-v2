"""Recognize native download operations without importing or evaluating a provider."""
import ast
import sys

MODULES = {"json", "sys", "os", "hashlib", "urllib.request", "urllib.parse", "yt_dlp"}
PRIVATE = ("cookie", "authorization", "token", "password", "secret", "proxy",
           "api_key", "apikey", "headers", "postprocessors", "netrc", "login")


def field(node, key):
    match node:
        case ast.Subscript(value=ast.Name(id=obj), slice=ast.Constant(value=name)) if name == key:
            return obj
        case ast.Call(func=ast.Attribute(value=ast.Name(id=obj), attr="get"),
                      args=[ast.Constant(value=name), *_]) if name == key:
            return obj


def classify(tree):
    imports = {}
    for node in ast.walk(tree):
        if isinstance(node, (ast.Import, ast.ImportFrom)):
            for alias in node.names:
                module = node.module if isinstance(node, ast.ImportFrom) else alias.name
                if module not in MODULES:
                    return
                if isinstance(node, ast.ImportFrom):
                    imports[alias.asname or alias.name] = module + "." + alias.name
                else:
                    imports[alias.asname or module] = module
        if isinstance(node, ast.Call) and ast.unparse(node.func) in {"eval", "exec", "compile", "getattr", "__import__"}:
            return
        if isinstance(node, (ast.Name, ast.Attribute, ast.Constant, ast.keyword)):
            text = ast.unparse(node).lower()
            if any(part in text for part in PRIVATE):
                return

    def named(func, target):
        name = ast.unparse(func)
        return any(name == key + target[len(module):] for key, module in imports.items()
                   if module == target or target.startswith(module + "."))

    def operation(stmt, req, resolve):
        match stmt:
            case ast.Expr(value=ast.Call(func=func, args=[url, out], keywords=[])):
                if (named(func, "urllib.request.urlretrieve")
                        and field(resolve(url), "url") == req and field(resolve(out), "out") == req):
                    return "direct"
            case ast.With(items=[ast.withitem(context_expr=ast.Call(func=func, args=args, keywords=[]),
                                               optional_vars=ast.Name(id=client))]):
                if not named(func, "yt_dlp.YoutubeDL") or len(args) > 1:
                    return
                if args:
                    opts = resolve(args[0])
                    if not isinstance(opts, ast.Dict) or any(not isinstance(k, ast.Constant) or
                            k.value not in {"quiet", "format", "outtmpl", "noplaylist"} for k in opts.keys):
                        return
                    for key, value in zip(opts.keys, opts.values):
                        if key.value == "outtmpl":
                            if field(resolve(value), "out") != req:
                                return
                        elif key.value == "format":
                            if not isinstance(value, ast.Constant) or value.value not in ("bestaudio", "bestaudio/best"):
                                return
                        elif not isinstance(value, ast.Constant) or value.value is not True:
                            return
                if len(stmt.body) != 1:
                    return
                match stmt.body[0]:
                    case ast.Expr(value=ast.Call(func=ast.Attribute(value=ast.Name(id=name), attr="download"),
                                                 args=[ast.List(elts=[url])], keywords=[])):
                        if name == client and field(resolve(url), "url") == req:
                            return "extractor"

    routes = []
    for block in ast.walk(tree):
        if not isinstance(block, (ast.Module, ast.FunctionDef)):
            continue
        bindings = {}

        def resolve(node):
            return bindings.get(node.id, node) if isinstance(node, ast.Name) else node

        for statement in block.body:
            match statement:
                case ast.Assign(targets=[ast.Name(id=key)], value=expr):
                    bindings[key] = expr
                case ast.If():
                    branch = statement
                    while isinstance(branch, ast.If):
                        match branch.test:
                            case ast.Compare(left=verb, ops=[ast.Eq()], comparators=[ast.Constant(value="fetch")]):
                                req = field(resolve(verb), "verb")
                                if req:
                                    tail = branch.body[1:]
                                    if tail and (len(tail) != 1 or not reply(tail[0])):
                                        return
                                    routes.append(operation(branch.body[0], req, resolve))
                        branch = branch.orelse[0] if len(branch.orelse) == 1 else None
    if len(routes) == 1:
        return routes[0]


def reply(stmt):
    match stmt:
        case ast.Return(value=ast.Dict()):
            return True
        case ast.Expr(value=ast.Call(func=ast.Name(id="print"), args=[
                ast.Call(func=ast.Attribute(value=ast.Name(id="json"), attr="dumps"),
                         args=[ast.Dict()], keywords=[])], keywords=[])):
            return True
    return False


if __name__ == "__main__":
    tree = ast.parse(sys.stdin.buffer.read().decode("utf-8-sig"))
    print(classify(tree) or "unsupported")
