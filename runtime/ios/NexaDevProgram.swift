import Foundation
import CoreFoundation
import SwiftUI

@inline(__always)
func nexaDevNumericDouble(_ value: Any) -> Double? {
    let valueType = type(of: value)
    if valueType == Double.self, let number = value as? Double { return number }
    if valueType == Float.self, let number = value as? Float { return Double(number) }
    if valueType == Int32.self, let number = value as? Int32 { return Double(number) }
    if valueType == Int64.self, let number = value as? Int64 { return Double(number) }
    if valueType == Int.self, let number = value as? Int { return Double(number) }
    if valueType == UInt32.self, let number = value as? UInt32 { return Double(number) }
    if valueType == UInt64.self, let number = value as? UInt64 { return Double(number) }
    if valueType == UInt.self, let number = value as? UInt { return Double(number) }
    if valueType == NSNumber.self, let number = value as? NSNumber { return number.doubleValue }
    return (value as? NSNumber)?.doubleValue
}

/// A shared field layout lets interpreted struct values use indexed storage
/// instead of allocating and hashing a Swift dictionary for every constructor.
final class NexaDevStructLayout {
    let name: String
    let fields: [String]
    private let indexes: [String: Int]

    init(name: String, fields: [String]) {
        self.name = name
        self.fields = fields
        indexes = Dictionary(uniqueKeysWithValues: fields.enumerated().map { ($0.element, $0.offset) })
    }

    func index(of field: String) -> Int? { indexes[field] }
}

final class NexaDevStructFieldAccessor {
    let name: String
    private var cachedLayout: NexaDevStructLayout?
    private var cachedIndex: Int?

    init(_ name: String) { self.name = name }

    func value(in source: Any) -> Any? {
        if let record = source as? NexaDevStructRecord {
            if cachedLayout === record.layout,
               let cachedIndex,
               let value = record.value(at: cachedIndex) {
                return value
            }
            let index = record.layout.index(of: name)
            cachedLayout = record.layout
            cachedIndex = index
            guard let index else { return nil }
            return record.value(at: index)
        }
        return (source as? [String: Any])?[name]
    }

    func doubleValue(in source: Any) -> Double? {
        guard let value = value(in: source) else { return nil }
        return nexaDevNumericDouble(value)
    }
}

final class NexaDevProgramArgumentBuffer {
    var values: [Any] = []

    init(capacity: Int) { values.reserveCapacity(capacity) }
}

/// Keeps the common small structs inline. A mapped struct is created once per
/// item per frame, so storing its fields in a separately allocated `[Any]`
/// array turns a hot collection transform into thousands of heap allocations.
/// Larger structs retain the array representation as a compatibility fallback.
private enum NexaDevStructValues {
    case one(Any)
    case two(Any, Any)
    case three(Any, Any, Any)
    case four(Any, Any, Any, Any)
    case five(Any, Any, Any, Any, Any)
    case six(Any, Any, Any, Any, Any, Any)
    case array([Any])

    init(_ values: [Any]) {
        switch values.count {
        case 1: self = .one(values[0])
        case 2: self = .two(values[0], values[1])
        case 3: self = .three(values[0], values[1], values[2])
        case 4: self = .four(values[0], values[1], values[2], values[3])
        case 5: self = .five(values[0], values[1], values[2], values[3], values[4])
        case 6: self = .six(values[0], values[1], values[2], values[3], values[4], values[5])
        default: self = .array(values)
        }
    }

    var count: Int {
        switch self {
        case .one: return 1
        case .two: return 2
        case .three: return 3
        case .four: return 4
        case .five: return 5
        case .six: return 6
        case .array(let values): return values.count
        }
    }

    func value(at index: Int) -> Any? {
        switch self {
        case .one(let a): return index == 0 ? a : nil
        case .two(let a, let b):
            switch index { case 0: return a; case 1: return b; default: return nil }
        case .three(let a, let b, let c):
            switch index { case 0: return a; case 1: return b; case 2: return c; default: return nil }
        case .four(let a, let b, let c, let d):
            switch index { case 0: return a; case 1: return b; case 2: return c; case 3: return d; default: return nil }
        case .five(let a, let b, let c, let d, let e):
            switch index { case 0: return a; case 1: return b; case 2: return c; case 3: return d; case 4: return e; default: return nil }
        case .six(let a, let b, let c, let d, let e, let f):
            switch index {
            case 0: return a
            case 1: return b
            case 2: return c
            case 3: return d
            case 4: return e
            case 5: return f
            default: return nil
            }
        case .array(let values): return values.indices.contains(index) ? values[index] : nil
        }
    }

    var array: [Any] {
        switch self {
        case .one(let a): return [a]
        case .two(let a, let b): return [a, b]
        case .three(let a, let b, let c): return [a, b, c]
        case .four(let a, let b, let c, let d): return [a, b, c, d]
        case .five(let a, let b, let c, let d, let e): return [a, b, c, d, e]
        case .six(let a, let b, let c, let d, let e, let f): return [a, b, c, d, e, f]
        case .array(let values): return values
        }
    }
}

struct NexaDevStructRecord: CustomStringConvertible {
    let layout: NexaDevStructLayout
    private let storage: NexaDevStructValues

    init(layout: NexaDevStructLayout, values: [Any]) {
        self.layout = layout
        storage = NexaDevStructValues(values)
    }

    var values: [Any] { storage.array }

    func value(at index: Int) -> Any? { storage.value(at: index) }

    func value(for field: String) -> Any? {
        guard let index = layout.index(of: field) else { return nil }
        return storage.value(at: index)
    }

    var dictionaryValue: [String: Any] {
        var result: [String: Any] = [:]
        result.reserveCapacity(min(layout.fields.count, storage.count))
        for (index, field) in layout.fields.enumerated() where index < storage.count {
            result[field] = storage.value(at: index)
        }
        return result
    }

    var description: String { String(describing: dictionaryValue) }
}

/// Compiled expression records for the iOS DevRuntime hot path.
///
/// Dev IR remains a versioned JSON wire format, but expressions in functions
/// and collection transforms are decoded once and evaluated through these
/// records. Unsupported expressions keep using the compatibility evaluator.
@MainActor
indirect enum NexaDevExpressionProgram {
    case raw(Any)
    case constant(Any)
    case state(String, Bool)
    case local(Int)
    case member(NexaDevExpressionProgram, String, Bool, NexaDevStructFieldAccessor)
    case arithmetic(String, NexaDevExpressionProgram, NexaDevExpressionProgram, String)
    case binary(String, NexaDevExpressionProgram, NexaDevExpressionProgram)
    case conditional(NexaDevExpressionProgram, NexaDevExpressionProgram, NexaDevExpressionProgram)
    case selection(
        NexaDevExpressionProgram,
        [(NexaDevExpressionProgram, NexaDevExpressionProgram)],
        NexaDevExpressionProgram?
    )
    case add(NexaDevExpressionProgram, NexaDevExpressionProgram, String?)
    case concat(NexaDevExpressionProgram, NexaDevExpressionProgram)
    case not(NexaDevExpressionProgram)
    case index(NexaDevExpressionProgram, NexaDevExpressionProgram)
    case call(
        String,
        [String],
        [NexaDevExpressionProgram],
        [String: Any],
        NexaDevStructLayout?,
        NexaDevProgramArgumentBuffer
    )
    case map(NexaDevExpressionProgram, Int, [String: Int], NexaDevExpressionProgram)

    var isCompileTimeConstant: Bool {
        if case .constant = self { return true }
        return false
    }

    private var isFloat64Program: Bool {
        switch self {
        case .constant(let value): return value is Double
        case .add(_, _, let type): return type == "Float64"
        case .arithmetic(_, _, _, let type): return type == "Float64"
        case .conditional(_, let thenValue, let elseValue):
            return thenValue.isFloat64Program && elseValue.isFloat64Program
        default: return false
        }
    }

    /// Keep Float64 subtrees unboxed while evaluating hot pure functions.
    /// The enclosing generic DevRuntime still receives a normal `Any` result,
    /// but intermediate arithmetic does not repeatedly bridge through NSNumber.
    func evaluateFloat64Synchronously(
        store: NexaDevStateStore,
        locals: NexaDevProgramLocals,
        scope: String
    ) -> Double? {
        switch self {
        case .constant(let value):
            return nexaDevNumericDouble(value)
        case .state(let name, let animated):
            let value = store.evaluateProgramState(name, animated: animated, locals: locals, scope: scope)
            return nexaDevNumericDouble(value)
        case .local(let slot):
            let value = locals.read(slot)
            return nexaDevNumericDouble(value)
        case .member(let base, let name, let optional, let accessor):
            guard let source = base.evaluateSynchronously(store: store, locals: locals, scope: scope) else { return nil }
            if optional && source is NSNull { return nil }
            let value = accessor.value(in: source) ?? store.evaluateProgramMember(source, name: name)
            return nexaDevNumericDouble(value)
        case .add(let left, let right, "Float64"):
            guard let lhs = left.evaluateFloat64Synchronously(store: store, locals: locals, scope: scope),
                  let rhs = right.evaluateFloat64Synchronously(store: store, locals: locals, scope: scope)
            else { return nil }
            return lhs + rhs
        case .arithmetic(let operation, let left, let right, "Float64"):
            guard let lhs = left.evaluateFloat64Synchronously(store: store, locals: locals, scope: scope),
                  let rhs = right.evaluateFloat64Synchronously(store: store, locals: locals, scope: scope)
            else { return nil }
            switch operation {
            case NexaDevArithmeticOperationKind.subtract: return lhs - rhs
            case NexaDevArithmeticOperationKind.multiply: return lhs * rhs
            case NexaDevArithmeticOperationKind.divide: return lhs / rhs
            case NexaDevArithmeticOperationKind.remainder: return lhs.truncatingRemainder(dividingBy: rhs)
            default: return nil
            }
        case .conditional(let condition, let thenValue, let elseValue):
            let conditionValue: Bool
            if let value = condition.evaluateBooleanSynchronously(store: store, locals: locals, scope: scope) {
                conditionValue = value
            } else if let value = condition.evaluateSynchronously(store: store, locals: locals, scope: scope) {
                conditionValue = store.truthy(value)
            } else {
                return nil
            }
            return (conditionValue ? thenValue : elseValue)
                .evaluateFloat64Synchronously(store: store, locals: locals, scope: scope)
        default:
            return nil
        }
    }

    private func evaluateBooleanSynchronously(
        store: NexaDevStateStore,
        locals: NexaDevProgramLocals,
        scope: String
    ) -> Bool? {
        switch self {
        case .constant(let value):
            return value as? Bool
        case .not(let expression):
            if let value = expression.evaluateBooleanSynchronously(store: store, locals: locals, scope: scope) {
                return !value
            }
            guard let value = expression.evaluateSynchronously(store: store, locals: locals, scope: scope) else { return nil }
            return !store.truthy(value)
        case .binary(let operation, let left, let right):
            if operation == NexaDevBinaryOperationKind.and || operation == NexaDevBinaryOperationKind.or {
                let lhs: Bool
                if let value = left.evaluateBooleanSynchronously(store: store, locals: locals, scope: scope) {
                    lhs = value
                } else if let value = left.evaluateSynchronously(store: store, locals: locals, scope: scope) {
                    lhs = store.truthy(value)
                } else {
                    return nil
                }
                if operation == NexaDevBinaryOperationKind.and && !lhs { return false }
                if operation == NexaDevBinaryOperationKind.or && lhs { return true }
                if let value = right.evaluateBooleanSynchronously(store: store, locals: locals, scope: scope) {
                    return value
                }
                guard let value = right.evaluateSynchronously(store: store, locals: locals, scope: scope) else { return nil }
                return store.truthy(value)
            }
            guard left.isFloat64Program,
                  right.isFloat64Program,
                  let lhs = left.evaluateFloat64Synchronously(store: store, locals: locals, scope: scope),
                  let rhs = right.evaluateFloat64Synchronously(store: store, locals: locals, scope: scope)
            else { return nil }
            switch operation {
            case NexaDevBinaryOperationKind.equal: return lhs == rhs
            case NexaDevBinaryOperationKind.notEqual: return lhs != rhs
            case NexaDevBinaryOperationKind.less: return lhs < rhs
            case NexaDevBinaryOperationKind.lessEqual: return lhs <= rhs
            case NexaDevBinaryOperationKind.greater: return lhs > rhs
            case NexaDevBinaryOperationKind.greaterEqual: return lhs >= rhs
            default: return nil
            }
        case .conditional(let condition, let thenValue, let elseValue):
            let conditionValue: Bool
            if let value = condition.evaluateBooleanSynchronously(store: store, locals: locals, scope: scope) {
                conditionValue = value
            } else if let value = condition.evaluateSynchronously(store: store, locals: locals, scope: scope) {
                conditionValue = store.truthy(value)
            } else {
                return nil
            }
            return (conditionValue ? thenValue : elseValue)
                .evaluateBooleanSynchronously(store: store, locals: locals, scope: scope)
        default:
            return nil
        }
    }

    func evaluate(
        store: NexaDevStateStore,
        locals: NexaDevProgramLocals,
        scope: String
    ) async throws -> Any {
        if canEvaluateSynchronously(store: store, visitingFunctions: []),
           let value = evaluateSynchronously(store: store, locals: locals, scope: scope) {
            return value
        }
        switch self {
        case .raw(let expression):
            return try await store.evaluateAsync(expression, locals: locals.dictionary(), scope: scope)
        case .constant(let value):
            return value
        case .state(let name, let animated):
            return store.evaluateProgramState(name, animated: animated, locals: locals, scope: scope)
        case .local(let slot):
            return locals.read(slot)
        case .member(let base, let name, let optional, let accessor):
            let value = try await base.evaluate(store: store, locals: locals, scope: scope)
            if optional && value is NSNull { return NSNull() }
            if let fieldValue = accessor.value(in: value) { return fieldValue }
            return store.evaluateProgramMember(value, name: name)
        case .arithmetic(let operation, let left, let right, let type):
            let leftValue = try await left.evaluate(store: store, locals: locals, scope: scope)
            let rightValue = try await right.evaluate(store: store, locals: locals, scope: scope)
            return store.evaluateProgramArithmetic(operation, leftValue, rightValue, type: type)
        case .binary(let operation, let left, let right):
            let leftValue = try await left.evaluate(store: store, locals: locals, scope: scope)
            if operation == NexaDevBinaryOperationKind.and && !store.truthy(leftValue) { return false }
            if operation == NexaDevBinaryOperationKind.or && store.truthy(leftValue) { return true }
            let rightValue = try await right.evaluate(store: store, locals: locals, scope: scope)
            return store.compare(operation, leftValue, rightValue)
        case .conditional(let condition, let thenValue, let elseValue):
            let conditionValue = try await condition.evaluate(store: store, locals: locals, scope: scope)
            let branch = store.truthy(conditionValue) ? thenValue : elseValue
            return try await branch.evaluate(store: store, locals: locals, scope: scope)
        case .selection(let selectorProgram, let cases, let fallback):
            let selector = try await selectorProgram.evaluate(store: store, locals: locals, scope: scope)
            for (candidateProgram, resultProgram) in cases {
                let candidate = try await candidateProgram.evaluate(store: store, locals: locals, scope: scope)
                if store.compare(NexaDevBinaryOperationKind.equal, selector, candidate) {
                    return try await resultProgram.evaluate(store: store, locals: locals, scope: scope)
                }
            }
            guard let fallback else { return NSNull() }
            return try await fallback.evaluate(store: store, locals: locals, scope: scope)
        case .add(let left, let right, let type):
            let leftValue = try await left.evaluate(store: store, locals: locals, scope: scope)
            let rightValue = try await right.evaluate(store: store, locals: locals, scope: scope)
            if let type { return store.evaluateProgramArithmetic(NexaDevExprKind.add, leftValue, rightValue, type: type) }
            if leftValue is String || rightValue is String {
                return store.stringify(leftValue) + store.stringify(rightValue)
            }
            let sum = store.number(leftValue) + store.number(rightValue)
            return sum.rounded() == sum ? Int64(sum) as Any : sum as Any
        case .concat(let left, let right):
            let leftValue = try await left.evaluate(store: store, locals: locals, scope: scope)
            let rightValue = try await right.evaluate(store: store, locals: locals, scope: scope)
            return store.stringify(leftValue) + store.stringify(rightValue)
        case .not(let expression):
            return !store.truthy(try await expression.evaluate(store: store, locals: locals, scope: scope))
        case .index(let collectionExpression, let indexExpression):
            let collection = try await collectionExpression.evaluate(store: store, locals: locals, scope: scope)
            let indexValue = try await indexExpression.evaluate(store: store, locals: locals, scope: scope)
            let index = (indexValue as? NSNumber)?.intValue ?? -1
            if let values = collection as? [Any], values.indices.contains(index) { return values[index] }
            if let values = collection as? [String: Any] { return values[store.stringify(indexValue)] ?? NSNull() }
            return NSNull()
        case .call(let name, let fields, let arguments, let rawCall, let layout, _):
            var values: [Any] = []
            values.reserveCapacity(arguments.count)
            for argument in arguments {
                values.append(try await argument.evaluate(store: store, locals: locals, scope: scope))
            }
            if !fields.isEmpty {
                guard fields.count == values.count else { return NSNull() }
                if let layout { return NexaDevStructRecord(layout: layout, values: values) }
                var instance: [String: Any] = [:]
                instance.reserveCapacity(fields.count)
                for (field, value) in zip(fields, values) { instance[field] = value }
                return instance
            }
            return try await store.invokeProgramFunction(
                name,
                arguments: values,
                call: rawCall,
                locals: locals,
                scope: scope
            )
        case .map(let collectionExpression, let slot, let slots, let body):
            let collectionValue = try await collectionExpression.evaluate(store: store, locals: locals, scope: scope)
            let values = collectionValue as? [Any] ?? []
            let closureLocals = NexaDevProgramLocals(parent: locals, slots: slots, capacity: slots.count)
            var mapped: [Any] = []
            mapped.reserveCapacity(values.count)
            for value in values {
                closureLocals.bind(slot, value)
                mapped.append(try await body.evaluate(store: store, locals: closureLocals, scope: scope))
            }
            return mapped
        }
    }

    /// Synchronous subset used while SwiftUI builds native nodes. The renderer
    /// must not bridge through the async interpreter for ordinary typed values
    /// such as state, struct fields, arithmetic, and collection transforms.
    func evaluateSynchronously(
        store: NexaDevStateStore,
        locals: NexaDevProgramLocals,
        scope: String
    ) -> Any? {
        switch self {
        case .raw(let expression):
            return store.evaluateLegacy(expression, locals: locals.dictionary(), scope: scope)
        case .constant(let value):
            return value
        case .state(let name, let animated):
            return store.evaluateProgramState(name, animated: animated, locals: locals, scope: scope)
        case .local(let slot):
            return locals.read(slot)
        case .member(let base, let name, let optional, let accessor):
            guard let value = base.evaluateSynchronously(store: store, locals: locals, scope: scope) else { return nil }
            if optional && value is NSNull { return NSNull() }
            if let fieldValue = accessor.value(in: value) { return fieldValue }
            return store.evaluateProgramMember(value, name: name)
        case .arithmetic(let operation, let left, let right, let type):
            if type == "Float64",
               let value = evaluateFloat64Synchronously(store: store, locals: locals, scope: scope) {
                return value
            }
            guard let leftValue = left.evaluateSynchronously(store: store, locals: locals, scope: scope),
                  let rightValue = right.evaluateSynchronously(store: store, locals: locals, scope: scope)
            else { return nil }
            return store.evaluateProgramArithmetic(operation, leftValue, rightValue, type: type)
        case .binary(let operation, let left, let right):
            if let value = evaluateBooleanSynchronously(store: store, locals: locals, scope: scope) { return value }
            guard let leftValue = left.evaluateSynchronously(store: store, locals: locals, scope: scope) else { return nil }
            if operation == NexaDevBinaryOperationKind.and && !store.truthy(leftValue) { return false }
            if operation == NexaDevBinaryOperationKind.or && store.truthy(leftValue) { return true }
            guard let rightValue = right.evaluateSynchronously(store: store, locals: locals, scope: scope) else { return nil }
            return store.compare(operation, leftValue, rightValue)
        case .conditional(let condition, let thenValue, let elseValue):
            let conditionValue: Bool
            if let evaluated = condition.evaluateBooleanSynchronously(store: store, locals: locals, scope: scope) {
                conditionValue = evaluated
            } else if let evaluated = condition.evaluateSynchronously(store: store, locals: locals, scope: scope) {
                conditionValue = store.truthy(evaluated)
            } else {
                return nil
            }
            let branch = conditionValue ? thenValue : elseValue
            return branch.evaluateSynchronously(store: store, locals: locals, scope: scope)
        case .selection(let selectorProgram, let cases, let fallback):
            guard let selector = selectorProgram.evaluateSynchronously(store: store, locals: locals, scope: scope) else {
                return nil
            }
            for (candidateProgram, resultProgram) in cases {
                guard let candidate = candidateProgram.evaluateSynchronously(store: store, locals: locals, scope: scope) else {
                    return nil
                }
                if store.compare(NexaDevBinaryOperationKind.equal, selector, candidate) {
                    return resultProgram.evaluateSynchronously(store: store, locals: locals, scope: scope)
                }
            }
            return fallback?.evaluateSynchronously(store: store, locals: locals, scope: scope) ?? NSNull()
        case .add(let left, let right, let type):
            if type == "Float64",
               let sum = evaluateFloat64Synchronously(store: store, locals: locals, scope: scope) {
                return sum
            }
            guard let leftValue = left.evaluateSynchronously(store: store, locals: locals, scope: scope),
                  let rightValue = right.evaluateSynchronously(store: store, locals: locals, scope: scope)
            else { return nil }
            if let type { return store.evaluateProgramArithmetic(NexaDevExprKind.add, leftValue, rightValue, type: type) }
            if leftValue is String || rightValue is String {
                return store.stringify(leftValue) + store.stringify(rightValue)
            }
            let sum = store.number(leftValue) + store.number(rightValue)
            return sum.rounded() == sum ? Int64(sum) as Any : sum as Any
        case .concat(let left, let right):
            guard let leftValue = left.evaluateSynchronously(store: store, locals: locals, scope: scope),
                  let rightValue = right.evaluateSynchronously(store: store, locals: locals, scope: scope)
            else { return nil }
            return store.stringify(leftValue) + store.stringify(rightValue)
        case .not(let expression):
            guard let value = expression.evaluateSynchronously(store: store, locals: locals, scope: scope) else { return nil }
            return !store.truthy(value)
        case .index(let collectionExpression, let indexExpression):
            guard let collection = collectionExpression.evaluateSynchronously(store: store, locals: locals, scope: scope),
                  let indexValue = indexExpression.evaluateSynchronously(store: store, locals: locals, scope: scope)
            else { return nil }
            let index = (indexValue as? NSNumber)?.intValue ?? -1
            if let values = collection as? [Any], values.indices.contains(index) { return values[index] }
            if let values = collection as? [String: Any] { return values[store.stringify(indexValue)] ?? NSNull() }
            return NSNull()
        case .call(let name, let fields, let arguments, _, let layout, let buffer):
            buffer.values.removeAll(keepingCapacity: true)
            for argument in arguments {
                guard let value = argument.evaluateSynchronously(store: store, locals: locals, scope: scope) else { return nil }
                buffer.values.append(value)
            }
            if !fields.isEmpty {
                guard fields.count == arguments.count else { return nil }
                if let layout { return NexaDevStructRecord(layout: layout, values: buffer.values) }
                var instance: [String: Any] = [:]
                instance.reserveCapacity(fields.count)
                for (field, value) in zip(fields, buffer.values) { instance[field] = value }
                return instance
            }
            return store.invokeProgramFunctionSynchronously(
                name,
                arguments: buffer.values,
                parent: locals,
                scope: scope
            )
        case .map(let collectionExpression, let slot, let slots, let body):
            guard let collectionValue = collectionExpression.evaluateSynchronously(store: store, locals: locals, scope: scope) else { return nil }
            let values = collectionValue as? [Any] ?? []
            let closureLocals = NexaDevProgramLocals(parent: locals, slots: slots, capacity: slots.count)
            var mapped: [Any] = []
            mapped.reserveCapacity(values.count)
            for value in values {
                closureLocals.bind(slot, value)
                guard let result = body.evaluateSynchronously(store: store, locals: closureLocals, scope: scope) else { return nil }
                mapped.append(result)
            }
            return mapped
        }
    }

    func canEvaluateSynchronously(
        store: NexaDevStateStore,
        visitingFunctions: Set<String>
    ) -> Bool {
        switch self {
        case .raw:
            return false
        case .constant, .state, .local:
            return true
        case .member(let base, _, _, _), .not(let base):
            return base.canEvaluateSynchronously(store: store, visitingFunctions: visitingFunctions)
        case .arithmetic(_, let left, let right, _),
             .binary(_, let left, let right),
             .add(let left, let right, _),
             .concat(let left, let right),
             .index(let left, let right):
            return left.canEvaluateSynchronously(store: store, visitingFunctions: visitingFunctions)
                && right.canEvaluateSynchronously(store: store, visitingFunctions: visitingFunctions)
        case .conditional(let condition, let thenValue, let elseValue):
            return condition.canEvaluateSynchronously(store: store, visitingFunctions: visitingFunctions)
                && thenValue.canEvaluateSynchronously(store: store, visitingFunctions: visitingFunctions)
                && elseValue.canEvaluateSynchronously(store: store, visitingFunctions: visitingFunctions)
        case .selection(let selector, let cases, let fallback):
            return selector.canEvaluateSynchronously(store: store, visitingFunctions: visitingFunctions)
                && cases.allSatisfy { value, result in
                    value.canEvaluateSynchronously(store: store, visitingFunctions: visitingFunctions)
                        && result.canEvaluateSynchronously(store: store, visitingFunctions: visitingFunctions)
                }
                && (fallback?.canEvaluateSynchronously(store: store, visitingFunctions: visitingFunctions) ?? true)
        case .call(let name, let fields, let arguments, _, _, _):
            guard arguments.allSatisfy({ $0.canEvaluateSynchronously(store: store, visitingFunctions: visitingFunctions) }) else {
                return false
            }
            return !fields.isEmpty
                || store.canInvokeProgramFunctionSynchronously(named: name, visitingFunctions: visitingFunctions)
        case .map(let collection, _, _, let body):
            return collection.canEvaluateSynchronously(store: store, visitingFunctions: visitingFunctions)
                && body.canEvaluateSynchronously(store: store, visitingFunctions: visitingFunctions)
        }
    }

    static func compile(_ raw: Any, slots: [String: Int] = [:]) -> NexaDevExpressionProgram? {
        guard let expression = raw as? [String: Any],
              let (kind, payload) = expression.first
        else { return nil }

        func child(_ value: Any?) -> NexaDevExpressionProgram {
            guard let value else { return .constant(NSNull()) }
            return compile(value, slots: slots) ?? .raw(value)
        }

        switch kind {
        case NexaDevExprKind.located:
            return child((payload as? [String: Any])?["expression"])
        case NexaDevExprKind.literalString:
            return .constant(payload as? String ?? "")
        case NexaDevExprKind.adaptiveColor:
            return .constant(payload as? [String: Any] ?? [:])
        case NexaDevExprKind.literalBool:
            return .constant(payload as? Bool ?? false)
        case NexaDevExprKind.nullValue:
            return .constant(NSNull())
        case NexaDevExprKind.literalNumber:
            guard let fields = payload as? [String: Any] else { return nil }
            return .constant(parseNumber(fields["raw"] as? String ?? "0", type: fields["ty"] as? String ?? "Int32"))
        case NexaDevExprKind.state, NexaDevExprKind.animatedState:
            guard let parts = payload as? [Any], let name = parts.first as? String, !name.isEmpty else { return nil }
            if let slot = slots[name] { return .local(slot) }
            return .state(name, kind == NexaDevExprKind.animatedState)
        case NexaDevExprKind.member:
            guard let fields = payload as? [String: Any],
                  let name = fields["name"] as? String,
                  let memberKind = fields["kind"] as? [String: Any],
                  memberKind["StructField"] != nil || memberKind["ClassField"] != nil
            else { return nil }
            return .member(
                child(fields["base"]),
                name,
                fields["optional"] as? Bool ?? false,
                NexaDevStructFieldAccessor(name)
            )
        case NexaDevExprKind.arithmetic:
            guard let fields = payload as? [String: Any],
                  let operation = fields["op"] as? String,
                  [NexaDevArithmeticOperationKind.subtract, NexaDevArithmeticOperationKind.multiply,
                   NexaDevArithmeticOperationKind.divide, NexaDevArithmeticOperationKind.remainder].contains(operation)
            else { return nil }
            return .arithmetic(
                operation,
                child(fields["left"]),
                child(fields["right"]),
                fields["ty"] as? String ?? "Int32"
            )
        case NexaDevExprKind.binary:
            guard let fields = payload as? [String: Any],
                  let operation = fields["op"] as? String,
                  [NexaDevBinaryOperationKind.and, NexaDevBinaryOperationKind.or,
                   NexaDevBinaryOperationKind.contains, NexaDevBinaryOperationKind.equal,
                   NexaDevBinaryOperationKind.notEqual, NexaDevBinaryOperationKind.less,
                   NexaDevBinaryOperationKind.lessEqual, NexaDevBinaryOperationKind.greater,
                   NexaDevBinaryOperationKind.greaterEqual].contains(operation)
            else { return nil }
            return .binary(operation, child(fields["left"]), child(fields["right"]))
        case NexaDevExprKind.conditional:
            guard let fields = payload as? [String: Any] else { return nil }
            return .conditional(child(fields["condition"]), child(fields["then_value"]), child(fields["else_value"]))
        case NexaDevExprKind.selection:
            guard let fields = payload as? [String: Any],
                  let selector = fields["value"]
            else { return nil }
            let rawCases = fields["cases"] as? [[String: Any]] ?? []
            var cases: [(NexaDevExpressionProgram, NexaDevExpressionProgram)] = []
            cases.reserveCapacity(rawCases.count)
            for selectionCase in rawCases {
                guard let value = selectionCase["value"], let result = selectionCase["result"] else { return nil }
                cases.append((child(value), child(result)))
            }
            let fallback = fields["else_value"].map(child)
            return .selection(child(selector), cases, fallback)
        case NexaDevExprKind.add, NexaDevExprKind.concat:
            guard let parts = payload as? [Any], parts.count >= 2 else { return nil }
            let left = child(parts[0])
            let right = child(parts[1])
            if kind == NexaDevExprKind.add {
                return .add(left, right, parts.count > 2 ? parts[2] as? String : nil)
            }
            return .concat(left, right)
        case NexaDevExprKind.negate:
            guard let fields = payload as? [String: Any] else { return nil }
            return .arithmetic(
                NexaDevArithmeticOperationKind.subtract,
                .constant(parseNumber("0", type: fields["ty"] as? String ?? "Int32")),
                child(fields["value"]),
                fields["ty"] as? String ?? "Int32"
            )
        case NexaDevExprKind.not:
            return .not(child(payload))
        case NexaDevExprKind.index:
            guard let fields = payload as? [String: Any] else { return nil }
            return .index(child(fields["collection"]), child(fields["index"]))
        case NexaDevExprKind.call:
            guard let call = payload as? [String: Any],
                  let name = call["name"] as? String, !name.isEmpty
            else { return nil }
            let rawArguments = call["arguments"] as? [Any] ?? []
            var arguments: [NexaDevExpressionProgram] = []
            arguments.reserveCapacity(rawArguments.count)
            for argument in rawArguments { arguments.append(child(argument)) }
            if call["is_constructor"] as? Bool == true,
               let layout = structConstructorLayout(call), layout.fields.count == arguments.count {
                return .call(name, layout.fields, arguments, call, layout, NexaDevProgramArgumentBuffer(capacity: arguments.count))
            }
            guard call["is_constructor"] as? Bool != true else { return nil }
            return .call(name, [], arguments, call, nil, NexaDevProgramArgumentBuffer(capacity: arguments.count))
        case NexaDevExprKind.collectionTransform:
            guard let fields = payload as? [String: Any],
                  fields["operation"] as? String == NexaDevCollectionTransformKind.map,
                  let closure = (fields["closure"] as? [String: Any])?[NexaDevExprKind.closure] as? [String: Any],
                  let parameters = closure["parameters"] as? [String], parameters.count == 1,
                  !parameters[0].isEmpty,
                  let body = closure["body"]
            else { return nil }
            let closureSlots = [parameters[0]: 0]
            return .map(child(fields["collection"]), 0, closureSlots, child(body))
        default:
            return nil
        }
    }

    private static func structConstructorLayout(_ call: [String: Any]) -> NexaDevStructLayout? {
        guard let returnType = call["return_type"] as? [String: Any],
              let structure = returnType["Struct"] as? [String: Any],
              let rawFields = structure["fields"] as? [Any]
        else { return nil }
        var fields: [String] = []
        fields.reserveCapacity(rawFields.count)
        for raw in rawFields {
            if let tuple = raw as? [Any], let name = tuple.first as? String, !name.isEmpty {
                fields.append(name)
            } else if let field = raw as? [String: Any], let name = field["name"] as? String, !name.isEmpty {
                fields.append(name)
            } else {
                return nil
            }
        }
        guard !fields.isEmpty else { return nil }
        return NexaDevStructLayout(name: structure["name"] as? String ?? "", fields: fields)
    }

    private static func parseNumber(_ raw: String, type: String) -> Any {
        switch type {
        case "Int8": return Int8(raw) ?? 0
        case "Int16": return Int16(raw) ?? 0
        case "Int32": return Int32(raw) ?? 0
        case "Int64": return Int64(raw) ?? 0
        case "UInt8": return UInt8(raw) ?? 0
        case "UInt16": return UInt16(raw) ?? 0
        case "UInt32": return UInt32(raw) ?? 0
        case "UInt64": return UInt64(raw) ?? 0
        case "Float32": return Float(raw) ?? 0
        case "Float64": return Double(raw) ?? 0
        default: return raw.contains(".") ? (Double(raw) ?? 0) as Any : (Int64(raw) ?? 0) as Any
        }
    }
}

@MainActor
final class NexaDevProgramLocals {
    private var parentValues: [String: Any]
    private var parentLocals: NexaDevProgramLocals?
    private let slots: [String: Int]
    private var values: [Any]

    init(parent: [String: Any], slots: [String: Int] = [:], capacity: Int = 0) {
        parentValues = parent
        parentLocals = nil
        self.slots = slots
        values = Array(repeating: NSNull(), count: capacity)
    }

    init(parent: NexaDevProgramLocals, slots: [String: Int], capacity: Int) {
        parentValues = [:]
        parentLocals = parent
        self.slots = slots
        values = Array(repeating: NSNull(), count: capacity)
    }

    subscript(name: String) -> Any? {
        if let slot = slots[name] { return values[slot] }
        return parentLocals?[name] ?? parentValues[name]
    }

    func read(_ slot: Int) -> Any { values[slot] }

    func bind(_ slot: Int, _ value: Any) { values[slot] = value }

    func rebind(parent: NexaDevProgramLocals) {
        parentValues.removeAll(keepingCapacity: true)
        parentLocals = parent
    }

    func dictionary() -> [String: Any] {
        var result = parentLocals?.dictionary() ?? parentValues
        result.reserveCapacity(result.count + slots.count)
        for (name, slot) in slots { result[name] = values[slot] }
        return result
    }
}

@MainActor
struct NexaDevFunctionProgram {
    let parameters: [String]
    let slots: [String: Int]
    let locals: [(Int, NexaDevExpressionProgram)]
    let body: NexaDevExpressionProgram?
    private let actionBody: NexaDevFunctionActionBody?

    func invoke(
        store: NexaDevStateStore,
        arguments: [Any],
        parent: NexaDevProgramLocals,
        scope: String
    ) async throws -> Any {
        guard arguments.count == parameters.count else { return NSNull() }
        let frame = NexaDevProgramLocals(parent: parent, slots: slots, capacity: slots.count)
        for (index, value) in arguments.enumerated() { frame.bind(index, value) }
        for (slot, expression) in locals {
            frame.bind(slot, try await expression.evaluate(store: store, locals: frame, scope: scope))
        }
        if let body {
            return try await body.evaluate(store: store, locals: frame, scope: scope)
        }
        guard let actionBody else { return NSNull() }
        switch try await actionBody.execute(store: store, locals: frame, scope: scope) {
        case .returned(let value): return value
        case .normal, .break, .continue: return NSNull()
        }
    }

    func canInvokeSynchronously(
        store: NexaDevStateStore,
        visitingFunctions: Set<String>
    ) -> Bool {
        locals.allSatisfy {
            $0.1.canEvaluateSynchronously(store: store, visitingFunctions: visitingFunctions)
        } && (body?.canEvaluateSynchronously(store: store, visitingFunctions: visitingFunctions)
            ?? actionBody?.canEvaluateSynchronously(store: store, visitingFunctions: visitingFunctions)
            ?? false)
    }

    func invokeSynchronously(
        store: NexaDevStateStore,
        arguments: [Any],
        frame: NexaDevProgramLocals,
        parent: NexaDevProgramLocals,
        scope: String
    ) -> Any? {
        guard arguments.count == parameters.count else { return nil }
        frame.rebind(parent: parent)
        for (index, value) in arguments.enumerated() { frame.bind(index, value) }
        for (slot, expression) in locals {
            guard let value = expression.evaluateSynchronously(store: store, locals: frame, scope: scope) else { return nil }
            frame.bind(slot, value)
        }
        if let body { return body.evaluateSynchronously(store: store, locals: frame, scope: scope) }
        guard let actionBody else { return nil }
        if case .returned(let value) = actionBody.executeSynchronously(store: store, locals: frame, scope: scope) {
            return value
        }
        return NSNull()
    }

    static func compile(_ declaration: [String: Any]) -> NexaDevFunctionProgram? {
        guard let rawParameters = declaration["parameters"] as? [[String: Any]],
              (declaration["body"] != nil || declaration["body_actions"] != nil)
        else { return nil }
        let bodyActions = declaration["body_actions"] as? [Any]
        guard declaration["body_actions"] == nil || bodyActions != nil else { return nil }
        var parameters: [String] = []
        var slots: [String: Int] = [:]
        parameters.reserveCapacity(rawParameters.count)
        slots.reserveCapacity(rawParameters.count)
        for parameter in rawParameters {
            guard let name = parameter["name"] as? String, !name.isEmpty else { return nil }
            slots[name] = slots.count
            parameters.append(name)
        }
        if let bodyActions, !collectFunctionActionSlots(bodyActions, slots: &slots) { return nil }
        let rawLocals = declaration["locals"] as? [[String: Any]] ?? []
        var localNames: [String] = []
        localNames.reserveCapacity(rawLocals.count)
        for local in rawLocals {
            guard let name = local["name"] as? String, !name.isEmpty else { return nil }
            if slots[name] == nil { slots[name] = slots.count }
            localNames.append(name)
        }
        var locals: [(Int, NexaDevExpressionProgram)] = []
        locals.reserveCapacity(rawLocals.count)
        for (index, local) in rawLocals.enumerated() {
            guard let initial = local["initial"],
                  let expression = NexaDevExpressionProgram.compile(initial, slots: slots),
                  let slot = slots[localNames[index]]
            else { return nil }
            locals.append((slot, expression))
        }
        let compiledBody: NexaDevExpressionProgram?
        if bodyActions == nil {
            guard let rawBody = declaration["body"],
                  let compiled = NexaDevExpressionProgram.compile(rawBody, slots: slots)
            else { return nil }
            compiledBody = compiled
        } else {
            compiledBody = nil
        }
        let compiledActions = bodyActions.flatMap { NexaDevFunctionActionBody.compile($0, slots: slots) }
        if bodyActions != nil && compiledActions == nil { return nil }
        return NexaDevFunctionProgram(
            parameters: parameters,
            slots: slots,
            locals: locals,
            body: compiledBody,
            actionBody: compiledActions
        )
    }
}

@MainActor
private indirect enum NexaDevFunctionInstruction {
    case bind(Int, NexaDevExpressionProgram)
    case returned(NexaDevExpressionProgram)
    case assign(String, Int?, NexaDevExpressionProgram)
    case expression(NexaDevExpressionProgram)
    case branch(NexaDevExpressionProgram, NexaDevFunctionActionBody, NexaDevFunctionActionBody?)
}

@MainActor
private struct NexaDevFunctionActionBody {
    let instructions: [NexaDevFunctionInstruction]

    func canEvaluateSynchronously(store: NexaDevStateStore, visitingFunctions: Set<String>) -> Bool {
        instructions.allSatisfy { instruction in
            switch instruction {
            case .bind(_, let expression), .returned(let expression), .assign(_, _, let expression), .expression(let expression):
                return expression.canEvaluateSynchronously(store: store, visitingFunctions: visitingFunctions)
            case .branch(let condition, let thenBody, let elseBody):
                return condition.canEvaluateSynchronously(store: store, visitingFunctions: visitingFunctions)
                    && thenBody.canEvaluateSynchronously(store: store, visitingFunctions: visitingFunctions)
                    && (elseBody?.canEvaluateSynchronously(store: store, visitingFunctions: visitingFunctions) ?? true)
            }
        }
    }

    func executeSynchronously(
        store: NexaDevStateStore,
        locals: NexaDevProgramLocals,
        scope: String
    ) -> NexaDevFunctionFlow {
        for instruction in instructions {
            switch instruction {
            case .bind(let slot, let expression):
                guard let value = expression.evaluateSynchronously(store: store, locals: locals, scope: scope) else { return .normal }
                locals.bind(slot, value)
            case .returned(let expression):
                guard let value = expression.evaluateSynchronously(store: store, locals: locals, scope: scope) else { return .normal }
                return .returned(value)
            case .assign(let name, let slot, let expression):
                guard let value = expression.evaluateSynchronously(store: store, locals: locals, scope: scope) else { return .normal }
                store.setValue(name, value: value, scope: scope)
                if let slot { locals.bind(slot, value) }
            case .expression(let expression):
                guard expression.evaluateSynchronously(store: store, locals: locals, scope: scope) != nil else { return .normal }
            case .branch(let condition, let thenBody, let elseBody):
                guard let value = condition.evaluateSynchronously(store: store, locals: locals, scope: scope) else { return .normal }
                let selected = store.truthy(value) ? thenBody : elseBody
                if let selected {
                    let flow = selected.executeSynchronously(store: store, locals: locals, scope: scope)
                    if case .normal = flow {} else { return flow }
                }
            }
        }
        return .normal
    }

    func execute(
        store: NexaDevStateStore,
        locals: NexaDevProgramLocals,
        scope: String
    ) async throws -> NexaDevFunctionFlow {
        for instruction in instructions {
            switch instruction {
            case .bind(let slot, let expression):
                locals.bind(slot, try await expression.evaluate(store: store, locals: locals, scope: scope))
            case .returned(let expression):
                return .returned(try await expression.evaluate(store: store, locals: locals, scope: scope))
            case .assign(let name, let slot, let expression):
                let value = try await expression.evaluate(store: store, locals: locals, scope: scope)
                store.setValue(name, value: value, scope: scope)
                if let slot { locals.bind(slot, value) }
            case .expression(let expression):
                _ = try await expression.evaluate(store: store, locals: locals, scope: scope)
            case .branch(let condition, let thenBody, let elseBody):
                let value = try await condition.evaluate(store: store, locals: locals, scope: scope)
                if let selected = store.truthy(value) ? thenBody : elseBody {
                    let flow = try await selected.execute(store: store, locals: locals, scope: scope)
                    if case .normal = flow {} else { return flow }
                }
            }
        }
        return .normal
    }

    static func compile(_ actions: [Any], slots: [String: Int]) -> NexaDevFunctionActionBody? {
        var instructions: [NexaDevFunctionInstruction] = []
        instructions.reserveCapacity(actions.count)
        for raw in actions {
            guard let action = raw as? [String: Any], let (kind, payload) = action.first else { return nil }
            let instruction: NexaDevFunctionInstruction
            switch kind {
            case NexaDevActionKind.letBinding:
                guard let binding = payload as? [String: Any],
                      let name = binding["name"] as? String,
                      let slot = slots[name],
                      let rawValue = binding["value"],
                      let value = NexaDevExpressionProgram.compile(rawValue, slots: slots)
                else { return nil }
                instruction = .bind(slot, value)
            case NexaDevActionKind.returnAction:
                guard let returned = payload as? [String: Any],
                      let rawValue = returned["value"],
                      let value = NexaDevExpressionProgram.compile(rawValue, slots: slots)
                else { return nil }
                instruction = .returned(value)
            case NexaDevActionKind.assign:
                guard let assignment = payload as? [String: Any],
                      let name = assignment["name"] as? String, !name.isEmpty,
                      let rawValue = assignment["value"],
                      let value = NexaDevExpressionProgram.compile(rawValue, slots: slots)
                else { return nil }
                instruction = .assign(name, slots[name], value)
            case NexaDevActionKind.expression:
                guard let value = NexaDevExpressionProgram.compile(payload, slots: slots) else { return nil }
                instruction = .expression(value)
            case NexaDevActionKind.ifAction:
                guard let branch = payload as? [String: Any],
                      let rawCondition = branch["condition"],
                      let condition = NexaDevExpressionProgram.compile(rawCondition, slots: slots),
                      let thenBody = compile(branch["then_branch"] as? [Any] ?? [], slots: slots)
                else { return nil }
                let elseBody: NexaDevFunctionActionBody?
                if let rawElse = branch["else_branch"] {
                    guard let actions = rawElse as? [Any], let compiled = compile(actions, slots: slots) else { return nil }
                    elseBody = compiled
                } else {
                    elseBody = nil
                }
                instruction = .branch(condition, thenBody, elseBody)
            default:
                return nil
            }
            instructions.append(instruction)
        }
        return NexaDevFunctionActionBody(instructions: instructions)
    }
}

@MainActor
private func collectFunctionActionSlots(_ actions: [Any], slots: inout [String: Int]) -> Bool {
    for raw in actions {
        guard let action = raw as? [String: Any], let (kind, payload) = action.first else { return false }
        switch kind {
        case NexaDevActionKind.letBinding:
            guard let binding = payload as? [String: Any],
                  let name = binding["name"] as? String, !name.isEmpty,
                  slots[name] == nil
            else { return false }
            slots[name] = slots.count
        case NexaDevActionKind.ifAction:
            guard let branch = payload as? [String: Any],
                  collectFunctionActionSlots(branch["then_branch"] as? [Any] ?? [], slots: &slots)
            else { return false }
            if let rawElse = branch["else_branch"] {
                guard let actions = rawElse as? [Any], collectFunctionActionSlots(actions, slots: &slots) else { return false }
            }
        default:
            continue
        }
    }
    return true
}
