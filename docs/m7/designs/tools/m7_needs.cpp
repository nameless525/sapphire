// Private parser for m7_needs.py. Link only Ast and Common. Use the same
// default parser flags as luau_runner.cpp, without declaration syntax or
// the experimental features enabled by the upstream AST dump CLI.
#include <Luau/Parser.h>

#include <algorithm>
#include <cmath>
#include <cstdlib>
#include <iomanip>
#include <iostream>
#include <locale>
#include <sstream>
#include <string>
#include <unordered_map>
#include <unordered_set>
#include <vector>

using namespace Luau;

[[noreturn]] static void reject(Position p, const char* reason)
{
    std::cerr << p.line + 1 << ':' << p.column + 1 << ": " << reason << '\n';
    std::exit(1);
}

// Keep type expressions out of grant inference, even inside typeof. In edit
// mode inspect annotations separately, including aliases and return packs.
struct EditTypes : AstVisitor
{
    bool visit(AstTypePack*) override { return true; }
    bool visit(AstType* type) override
    {
        if (auto ref = type->as<AstTypeReference>(); ref && !ref->prefix && ref->name == "any")
            reject(ref->nameLocation.begin, "avoid explicit any and use the declared pilot type");
        return true;
    }
};

static AstExpr* ungroup(AstExpr* expr)
{
    while (auto group = expr->as<AstExprGroup>())
        expr = group->expr;
    return expr;
}

static AstExpr* initializer(AstExpr* expr)
{
    expr = ungroup(expr);
    while (auto cast = expr->as<AstExprTypeAssertion>())
        expr = ungroup(cast->expr);
    return expr;
}

// Only the first three trips matter to the two-slot Knell host. Mirror the
// VM's inclusive comparisons and addition on doubles, including at 2^53.
static const char* literalTrips(AstStatFor* loop)
{
    auto number = [](AstExpr* expr) {
        expr = initializer(expr);
        double sign = 1;
        while (auto unary = expr->as<AstExprUnary>())
        {
            if (unary->op != AstExprUnary::Op::Minus)
                return std::nan("");
            expr = initializer(unary->expr);
            sign = -sign;
        }
        auto value = expr->as<AstExprConstantNumber>();
        return value ? sign * value->value : std::nan("");
    };
    double step = loop->step ? number(loop->step) : 1;
    double current = number(loop->from);
    double to = number(loop->to);
    if (!std::isfinite(current) || !std::isfinite(to) || !std::isfinite(step))
        return "";
    for (const char* trips : {"none", "once", "twice"})
    {
        if (step > 0 ? current > to : current < to)
            return trips;
        // FORNPREP and FORNLOOP use the descending test for both signed
        // zeros. A tiny nonzero step can also leave a rounded index stuck.
        double next = current + step;
        if (next == current)
            return "forever";
        current = next;
    }
    return "many";
}

static bool handlesFault(AstStat* node)
{
    if (!node)
        return false;
    if (auto block = node->as<AstStatBlock>())
    {
        for (auto stat : block->body)
        {
            if (handlesFault(stat))
                return true;
        }
        return false;
    }
    if (auto branch = node->as<AstStatIf>())
        return handlesFault(branch->thenbody) || handlesFault(branch->elsebody);
    if (node->is<AstStatReturn>() || node->is<AstStatBreak>() || node->is<AstStatContinue>() ||
        node->is<AstStatExpr>() || node->is<AstStatAssign>() || node->is<AstStatCompoundAssign>() ||
        node->is<AstStatWhile>() || node->is<AstStatRepeat>() ||
        node->is<AstStatFor>() || node->is<AstStatForIn>())
        return true;
    if (auto decl = node->as<AstStatLocal>())
    {
        for (auto val : decl->values)
        {
            if (initializer(val)->is<AstExprCall>())
                return true;
        }
    }
    return false;
}

// Expressions and edit-only effect markers, preserving child order. Each array starts with
// [kind, line, byte column, token]. Local identity is the declaration site.
// Type annotations (including typeof) are erased by AstVisitor by default.
struct Expressions : AstVisitor
{
    explicit Expressions(std::ostream& output) : output(output) {}

    std::ostream& output;
    std::unordered_set<AstExpr*> statements;
    std::unordered_set<AstExpr*> moduleInitializers;
    std::unordered_map<AstExpr*, AstLocal*> bindings;
    std::unordered_set<AstExpr*> discarded;
    std::unordered_set<AstExpr*> tested;
    std::unordered_set<AstExpr*> writes;
    std::unordered_map<AstExpr*, AstLocal*> localFunctions;
    std::unordered_map<AstStatBlock*, const char*> loops;
    bool edit = false;
    AstExpr* current = nullptr;
    AstExpr* conditionRoot = nullptr;
    unsigned depth = 0;
    unsigned count = 0;

    static std::string identity(AstLocal* local)
    {
        Position p = local->location.begin;
        return std::to_string(p.line) + "_" + std::to_string(p.column);
    }

    bool visit(AstStatTypeFunction* stat) override
    {
        reject(stat->location.begin, "type functions are outside the pilot");
    }

    // Preserve control flow in the otherwise flat statement stream. A split
    // follows the condition, so its calls are visible on both paths.
    void marker(AstStat* stat, const char* kind, const char* token = "")
    {
        Position p = stat->location.begin;
        output << ",[\"" << kind << "\"," << p.line + 1 << ',' << p.column + 1 << ",\"" << token << "\"]";
    }

    bool visit(AstStatIf* stat) override
    {
        // Statement conditions include nested elseif nodes. Keep these
        // separate from the narrower adjacent command-result test below.
        conditionRoot = initializer(stat->condition);
        stat->condition->visit(this);
        marker(stat, "split", "condition");
        stat->thenbody->visit(this);
        marker(stat, "alternative");
        if (stat->elsebody)
            stat->elsebody->visit(this);
        marker(stat, "join");
        return false;
    }

    bool visit(AstStatWhile* stat) override
    {
        conditionRoot = initializer(stat->condition);
        return true; // Luau visits the condition before the body.
    }

    bool visit(AstStatReturn* stat) override
    {
        for (auto expr : stat->list)
            expr->visit(this);
        marker(stat, "return", stat->list.size == 1 ? "single" : "");
        return false;
    }

    bool visit(AstStatForIn* stat) override
    {
        // The implicit iterator call has no AstExprCall.
        if (edit)
            marker(stat, "iterator");
        return true;
    }

    bool visit(AstStatBreak* stat) override
    {
        marker(stat, "break");
        return false;
    }

    bool visit(AstStatContinue* stat) override
    {
        marker(stat, "continue");
        return false;
    }

    bool visit(AstStatRepeat* stat) override
    {
        auto condition = initializer(stat->condition)->as<AstExprConstantBool>();
        marker(stat, "loop", condition ? (condition->value ? "once" : "forever") : "repeat");
        stat->body->visit(this);
        // A continue jumps to the condition. A break skips it entirely.
        marker(stat, "until");
        conditionRoot = initializer(stat->condition);
        stat->condition->visit(this);
        marker(stat, "end_loop");
        return false;
    }

    // The edit pilot accepts a direct if test or a single local tested in
    // the next statement of this block. Compare declaration identities.
    bool visit(AstStatBlock* block) override
    {
        AstStatLocal* prior = nullptr;
        for (auto stat : block->body)
        {
            if (auto loop = stat->as<AstStatWhile>())
            {
                auto condition = initializer(loop->condition)->as<AstExprConstantBool>();
                loops[loop->body] = condition ? (condition->value ? "forever" : "none") : "while";
            }
            if (auto loop = stat->as<AstStatFor>())
                loops[loop->body] = literalTrips(loop);
            if (auto loop = stat->as<AstStatForIn>())
                loops[loop->body] = "";
            // Unlike the module-only registration check, a bare command can
            // discard its result in any block. Keep function binding identity
            // for named callbacks such as the patrol's shared finish handler.
            if (auto statement = stat->as<AstStatExpr>())
                discarded.insert(ungroup(statement->expr));
            if (auto assign = stat->as<AstStatAssign>())
            {
                for (size_t i = 0; i < assign->vars.size; ++i)
                {
                    AstExpr* target = ungroup(assign->vars.data[i]);
                    writes.insert(target);
                    if (auto local = target->as<AstExprLocal>(); local && i < assign->values.size)
                    {
                        AstExpr* value = initializer(assign->values.data[i]);
                        if (edit || value->is<AstExprFunction>() || value->is<AstExprLocal>())
                            bindings[value] = local->local;
                    }
                }
            }
            if (auto update = stat->as<AstStatCompoundAssign>())
                writes.insert(ungroup(update->var));
            if (auto fn = stat->as<AstStatFunction>())
            {
                AstExpr* target = ungroup(fn->name);
                writes.insert(target);
                // "function f() end" also replaces a previously declared local.
                if (auto local = target->as<AstExprLocal>())
                    bindings[fn->func] = local->local;
            }
            if (auto fn = stat->as<AstStatLocalFunction>())
                localFunctions[fn->func] = fn->name;
            if (auto decl = stat->as<AstStatLocal>())
            {
                for (size_t i = 0; i < std::min(decl->vars.size, decl->values.size); ++i)
                {
                    AstExpr* value = initializer(decl->values.data[i]);
                    // Both previews follow direct callback aliases and
                    // immutable Boolean guards. Edits also track writes
                    // through local aliases of builtin libraries.
                    if (value->is<AstExprCall>() || value->is<AstExprLocal>() ||
                        value->is<AstExprConstantBool>() ||
                        (edit && (value->is<AstExprIfElse>() || value->is<AstExprGlobal>())))
                        bindings[value] = decl->vars.data[i];
                    if (auto fn = value->as<AstExprFunction>())
                        localFunctions[fn] = decl->vars.data[i];
                }
            }
            if (auto branch = stat->as<AstStatIf>(); branch &&
                (handlesFault(branch->thenbody) || handlesFault(branch->elsebody)))
            {
                // Assertions and parentheses preserve the tested result's
                // identity. Do not follow computed guards or other bindings.
                AstExpr* value = initializer(branch->condition);
                if (auto neg = value->as<AstExprUnary>(); neg && neg->op == AstExprUnary::Op::Not)
                    value = initializer(neg->expr);
                if (auto cmp = value->as<AstExprBinary>(); cmp &&
                    (cmp->op == AstExprBinary::CompareNe || cmp->op == AstExprBinary::CompareEq))
                {
                    AstExpr* left = initializer(cmp->left);
                    AstExpr* right = initializer(cmp->right);
                    if (right->is<AstExprConstantNil>())
                        value = left;
                    else if (left->is<AstExprConstantNil>())
                        value = right;
                }
                tested.insert(value);
                auto local = value->as<AstExprLocal>();
                if (local && prior && prior->vars.size == 1 && prior->values.size == 1 && local->local == prior->vars.data[0])
                    tested.insert(initializer(prior->values.data[0]));
            }
            prior = stat->as<AstStatLocal>();
        }
        // Keep the zero-trip path and the back edge distinct. A return
        // exits the handler while a break rejoins after the loop.
        if (auto loop = loops.find(block); loop != loops.end())
        {
            marker(block, "split", "zero_trip");
            marker(block, "loop", loop->second);
            for (auto stat : block->body)
                stat->visit(this);
            marker(block, "end_loop");
            marker(block, "join");
            return false;
        }
        return true;
    }

    bool visit(AstExpr* expr) override
    {
        if (expr == current)
            return true; // Traverse this expression's children through Luau's visitor.
        Position p = expr->location.begin;
        if (++depth > 96 || ++count > 16384)
            reject(p, "example exceeds the expression limit");
        if (edit)
        {
            // An assertion may narrow the apparent record type. Inspect the
            // literal itself for extra keys, preserving other computed forms.
            AstExpr* inner = nullptr;
            if (auto group = expr->as<AstExprGroup>())
                inner = group->expr;
            else if (auto cast = expr->as<AstExprTypeAssertion>(); cast && ungroup(cast->expr)->is<AstExprTable>())
                inner = cast->expr;
            if (inner)
            {
                inner->visit(this);
                --depth;
                return false;
            }
        }

        std::string kind = "other";
        std::string token;
        if (auto global = expr->as<AstExprGlobal>())
        {
            kind = "global";
            token = global->name.value;
        }
        else if (auto local = expr->as<AstExprLocal>())
        {
            kind = "local";
            token = identity(local->local);
        }
        else if (auto index = expr->as<AstExprIndexName>())
        {
            kind = index->op == ':' ? "method" : "field";
            if (index->op == ':')
                p = index->opPosition;
            token = index->index.value;
        }
        else if (expr->is<AstExprIndexExpr>())
            kind = "index";
        else if (auto call = expr->as<AstExprCall>())
        {
            if (call->typeArguments.size)
                reject(p, "explicit type arguments are outside the pilot");
            kind = statements.count(expr) ? "statement" : "call";
            if (moduleInitializers.count(expr))
                kind = "initializer";
            if (edit && tested.count(expr))
                token = "tested";
            else if (edit && discarded.count(expr))
                token = "discarded";
        }
        else if (auto fn = expr->as<AstExprFunction>())
        {
            kind = "function";
            if (auto decl = localFunctions.find(fn); decl != localFunctions.end())
            {
                kind = "local_function";
                token = identity(decl->second);
            }
            else if (fn->args.size == 1 && !fn->vararg && !fn->self)
                token = identity(fn->args.data[0]);
        }
        else if (auto table = expr->as<AstExprTable>())
        {
            kind = "record";
            // Project declarations use dense list literals for objectives
            // and UI dimensions. Never treat sparse or mixed tables as lists.
            bool list = edit && table->items.size != 0;
            for (const auto& item : table->items)
            {
                list = list && item.kind == AstExprTable::Item::Kind::List;
                if (item.kind != AstExprTable::Item::Kind::Record &&
                    !(edit && item.key && item.key->is<AstExprConstantString>()))
                    kind = "other";
            }
            if (list)
                kind = "array";
        }
        else if (auto str = expr->as<AstExprConstantString>())
        {
            kind = "string";
            token.assign(str->value.data, str->value.size);
        }
        else if (auto boolean = expr->as<AstExprConstantBool>())
        {
            kind = "boolean";
            token = boolean->value ? "true" : "false";
        }
        else if (auto number = expr->as<AstExprConstantNumber>())
        {
            // Round-trip Luau's parsed value with locale-independent formatting,
            // including hex and binary literals. Keep signs and type assertions as AST nodes.
            kind = "number";
            std::ostringstream value;
            value.imbue(std::locale::classic());
            value << std::setprecision(17) << number->value;
            token = value.str();
        }
        else if (auto unary = expr->as<AstExprUnary>(); unary && unary->op == AstExprUnary::Op::Minus)
            kind = "minus";
        else if (auto unary = expr->as<AstExprUnary>(); unary && unary->op == AstExprUnary::Op::Not)
            kind = "not";
        else if (auto binary = expr->as<AstExprBinary>(); edit && binary && binary->op == AstExprBinary::Div)
            kind = "divide";
        else if (auto binary = expr->as<AstExprBinary>(); edit && binary &&
            (binary->op == AstExprBinary::And || binary->op == AstExprBinary::Or))
            token = binary->op == AstExprBinary::And ? "and" : "or";
        else if (auto binary = expr->as<AstExprBinary>(); edit && binary && binary->op == AstExprBinary::CompareGe)
            token = ">=";
        else if (auto binary = expr->as<AstExprBinary>(); edit && binary &&
            (binary->op == AstExprBinary::CompareEq || binary->op == AstExprBinary::CompareNe))
            kind = binary->op == AstExprBinary::CompareEq ? "equal" : "unequal";
        else if (expr->is<AstExprTypeAssertion>())
            kind = "cast";
        else if (expr->is<AstExprGroup>())
            kind = "group";
        else if (expr->is<AstExprConstantNil>())
            kind = "nil";
        else if (expr->is<AstExprIfElse>())
            kind = "choice";

        // Preserve canonical ASCII identifiers and asset/ref/scenario keys (including
        // ':', '.', '/', '-' in string literals such as Ref.actor("core:knell_colossus")
        // or "ai-living-cafe-day-cycle"). Never serialize quotes, backslashes, or control codes.
        if (kind == "string")
        {
            if (token.size() > 96 ||
                token.find_first_not_of("abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_.:/-") != std::string::npos)
                token.clear();
        }
        else if (kind != "number" && !(kind == "other" && token == ">=") && (token.size() > 96 ||
            token.find_first_not_of("abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_") != std::string::npos))
        {
            reject(p, "unsupported identifier");
        }
        // Retain the full target for grant inference, including index expressions.
        // Both modes must invalidate reassigned local callback declarations.
        bool write = writes.count(expr);
        if (write)
        {
            auto local = expr->as<AstExprLocal>();
            const char* effect = local && !local->upvalue ? "local_write" : "write";
            output << ",[\"" << effect << "\"," << p.line + 1 << ',' << p.column + 1 << ",\""
                   << (local ? token : "") << "\"";
        }
        output << ",[\"" << kind << "\"," << p.line + 1 << ',' << p.column + 1 << ",\"" << token << "\"";
        if (auto binding = bindings.find(expr); binding != bindings.end())
            output << ",[\"binding\",0,0,\"" << identity(binding->second) << "\"]";
        if (edit && expr == conditionRoot)
            output << ",[\"condition\",0,0,\"\"]";
        // End positions are exclusive Luau byte columns. Retain the original
        // literal span even when escapes, comments or radix change its length.
        if (edit)
            output << ",[\"end\"," << expr->location.end.line + 1 << ',' << expr->location.end.column + 1 << ']';
        AstExpr* parent = current;
        current = expr;
        expr->visit(this);
        current = parent;
        output << ']';
        if (write)
            output << ']';
        --depth;
        return false;
    }
};

static void parseSource(const std::string& source, bool edit, bool declarationsOnly, std::ostream& output)
{
    Allocator allocator;
    AstNameTable names(allocator);
    ParseOptions options;
    options.captureComments = true;
    auto parsed = Parser::parse(source.data(), source.size(), names, allocator, options);
    if (!parsed.errors.empty())
    {
        // A parser message can quote arbitrary source bytes. Keep the private
        // stderr record bounded and ASCII, even for multiline string tokens.
        const auto& issue = parsed.errors.front();
        std::ostringstream reason;
        reason << "Luau syntax error: " << std::hex << std::setfill('0');
        const char* text = issue.what();
        for (size_t i = 0; i < 1024 && text[i]; ++i)
            reason << std::setw(2) << unsigned(static_cast<unsigned char>(text[i]));
        reject(issue.getLocation().begin, reason.str().c_str());
    }
    size_t offset = 0;
    unsigned line = 0;
    for (const auto& comment : parsed.commentLocations)
    {
        Position p = comment.location.begin;
        while (line < p.line)
        {
            size_t nl = source.find('\n', offset);
            if (nl == std::string::npos)
            {
                offset = source.size();
                line = p.line;
                break;
            }
            offset = nl + 1;
            ++line;
        }
        const size_t pos = (p.column <= source.size() - offset) ? (offset + p.column) : source.size();
        if (line >= 2 && pos < source.size() &&
            (source.compare(pos, 3, "--!") == 0 || source.compare(pos, 3, "--@") == 0))
        {
            const bool v5Grants = (line == 2 && p.column == 0 &&
                                   source.compare(pos, 10, "--@grants ") == 0);
            if (!v5Grants)
                reject(p, "keep directives in the two line header");
        }
    }
    Expressions visitor(output);
    if (declarationsOnly || edit)
    {
        EditTypes types;
        parsed.root->visit(&types);
        visitor.edit = true;
    }
    // A block such as "do return end" has no exported expressions but
    // can prevent subsequent project declarations from being installed.
    for (auto stat : parsed.root->body)
    {
        if (auto statement = stat->as<AstStatExpr>())
            visitor.statements.insert(statement->expr);
        else if (declarationsOnly)
            reject(stat->location.begin, "expected only direct project declarations");
        else if (auto local = stat->as<AstStatLocal>(); visitor.edit && local)
        {
            // The expression stream flattens do/if/loop blocks. Only direct
            // locals of this root block can declare state at installation.
            for (size_t i = 0; i < std::min(local->values.size, local->vars.size); ++i)
                visitor.moduleInitializers.insert(initializer(local->values.data[i]));
        }
    }
    output << "[\"root\",1,1,\"\"";
    parsed.root->visit(&visitor);
    output << "]\n";
}

// The caller sends a one-byte count, then a big-endian 32-bit byte length
// and the exact UTF-8 bytes of each edit. Replay individually on any failure.
static int parseBatch(bool edit)
{
    int count = std::cin.get();
    if (count < 1 || count > 16)
        return 2;
    std::vector<std::string> frames(count);
    for (auto& source : frames)
    {
        char length[4];
        if (!std::cin.read(length, sizeof(length)))
            return 2;
        unsigned size = 0;
        for (unsigned char byte : length)
            size = (size << 8) | byte;
        if (size > 64 * 1024)
            return 2;
        source.resize(size);
        if (!std::cin.read(source.data(), size))
            return 2;
    }
    if (std::cin.get() != std::char_traits<char>::eof() || !std::cin.eof())
        return 2;

    // Replace each frame with its AST. A late rejection must never publish
    // earlier results or a partially serialized tree.
    // Bound the whole reply as well as each input. A short source can
    // expand into thousands of trees, so send dense work to the one-file path.
    size_t remaining = 64 * 1024;
    for (auto& frame : frames)
    {
        std::ostringstream output;
        output.imbue(std::locale::classic());
        parseSource(frame, edit, false, output);
        if (!output || output.tellp() < 0 || static_cast<size_t>(output.tellp()) > remaining)
            return 2;
        frame = output.str();
        remaining -= frame.size();
    }
    for (const auto& line : frames)
        std::cout << line;
    return std::cout.flush() ? 0 : 2;
}

int main(int argc, char** argv)
{
    const std::string mode = argc == 2 ? argv[1] : "";
    if (mode == "--batch-edit" || mode == "--batch-preview")
        return parseBatch(mode == "--batch-edit");
    std::string source(std::istreambuf_iterator<char>(std::cin), {});
    parseSource(source, mode == "--edit", mode == "--declarations-only", std::cout);
}
