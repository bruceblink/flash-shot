// 仅在显式授权后读取 PNG 类型。输出采样误差，不输出或保存剪贴板内容。
import AppKit
import CoreGraphics
import Foundation
import ImageIO

private struct GridGeometry: Decodable {
    let content_x: Double
    let content_y: Double
    let content_width: Double
    let content_height: Double
    let backing_scale: Double
}

private struct Selection {
    let left: Int
    let top: Int
    let right: Int
    let bottom: Int
    var width: Int { right - left }
    var height: Int { bottom - top }
}

private struct Sample {
    let row: Int
    let column: Int
    let x: Int
    let y: Int
    let rgb: UInt32
}

private struct Failure: Error {
    let message: String
    init(_ message: String) { self.message = message }
}

private let colors: [[UInt32]] = [
    [0xFF0000, 0xFF8000, 0x80FF00, 0x00FF00],
    [0xFF00FF, 0xFFFFFF, 0x808080, 0x00FFFF],
    [0x8000FF, 0x202020, 0xC0C0C0, 0x0080FF],
    [0x0000FF, 0x004080, 0x808000, 0xFFFF00],
]

private struct Options {
    let geometry: URL
    let screenHeight: Int
    let selection: Selection
    let tolerance: Int

    init(_ arguments: [String]) throws {
        var geometry: URL?, screenHeight: Int?, selection: Selection?, tolerance = 16
        var allowRead = false
        var i = 0
        func integer(_ index: Int) throws -> Int {
            guard index < arguments.count, let value = Int(arguments[index]),
                  (0...1_000_000).contains(value) else { throw Failure("invalid numeric argument") }
            return value
        }
        while i < arguments.count {
            switch arguments[i] {
            case "--allow-read-png":
                allowRead = true; i += 1
            case "--geometry":
                guard i + 1 < arguments.count else { throw Failure("missing geometry path") }
                let path = arguments[i + 1]
                guard path.hasPrefix("/") else { throw Failure("geometry path must be absolute") }
                geometry = URL(fileURLWithPath: path); i += 2
            case "--screen-height":
                screenHeight = try integer(i + 1); i += 2
            case "--selection":
                selection = try Selection(left: integer(i + 1), top: integer(i + 2),
                                          right: integer(i + 3), bottom: integer(i + 4))
                i += 5
            case "--tolerance":
                tolerance = try integer(i + 1); i += 2
            default: throw Failure("unknown argument")
            }
        }
        guard allowRead, let geometry, let screenHeight, screenHeight > 0,
              let selection, selection.width > 0, selection.height > 0,
              selection.bottom <= screenHeight, tolerance <= 255 else {
            throw Failure("required options: --allow-read-png --geometry <absolute path> --screen-height <pixels> --selection <left top right bottom> [--tolerance 0..255]")
        }
        self.geometry = geometry; self.screenHeight = screenHeight
        self.selection = selection; self.tolerance = tolerance
    }
}

// AppKit 的左下角点坐标转成屏幕左上角物理像素，再映射到选区内部。
private func samplePoints(_ grid: GridGeometry, _ options: Options) throws -> [Sample] {
    let scale = grid.backing_scale
    let left = grid.content_x * scale
    let top = Double(options.screenHeight) - (grid.content_y + grid.content_height) * scale
    let width = grid.content_width * scale, height = grid.content_height * scale
    guard [scale, left, top, width, height].allSatisfy({ $0.isFinite }), scale > 0,
          left >= 0, top >= 0, width > 0, height > 0,
          top + height <= Double(options.screenHeight), left + width <= 1_000_000 else {
        throw Failure("invalid grid geometry")
    }
    let selection = options.selection
    var samples: [Sample] = []
    for row in 0..<4 {
        for column in 0..<4 {
            let x0 = max(left + Double(column) * width / 4, Double(selection.left))
            let x1 = min(left + Double(column + 1) * width / 4, Double(selection.right))
            let y0 = max(top + Double(row) * height / 4, Double(selection.top))
            let y1 = min(top + Double(row + 1) * height / 4, Double(selection.bottom))
            guard x1 - x0 >= 8, y1 - y0 >= 8 else {
                throw Failure("selection does not cover all 16 grid cells")
            }
            let x = Int(floor((x0 + x1) / 2)) - selection.left
            let y = Int(floor((y0 + y1) / 2)) - selection.top
            samples.append(Sample(row: row, column: column, x: x, y: y, rgb: colors[row][column]))
        }
    }
    return samples
}

private func raster(_ data: Data, _ selection: Selection) throws -> [UInt8] {
    let signature: [UInt8] = [137, 80, 78, 71, 13, 10, 26, 10]
    guard data.starts(with: signature), let source = CGImageSourceCreateWithData(data as CFData, nil),
          let image = CGImageSourceCreateImageAtIndex(source, 0, nil),
          image.width == selection.width, image.height == selection.height,
          image.width * image.height <= 67_108_864 else {
        throw Failure("clipboard PNG dimensions do not match the selected region")
    }
    let width = image.width, height = image.height
    var pixels = [UInt8](repeating: 0, count: width * height * 4)
    let rendered = pixels.withUnsafeMutableBytes { buffer -> Bool in
        guard let space = CGColorSpace(name: CGColorSpace.sRGB),
              let context = CGContext(data: buffer.baseAddress, width: width, height: height,
                  bitsPerComponent: 8, bytesPerRow: width * 4, space: space,
                  bitmapInfo: CGBitmapInfo.byteOrder32Big.rawValue | CGImageAlphaInfo.premultipliedLast.rawValue)
        else { return false }
        context.draw(image, in: CGRect(x: 0, y: 0, width: width, height: height))
        return true
    }
    guard rendered else { throw Failure("could not decode clipboard PNG") }
    return pixels
}

private func run() throws -> Bool {
    let options = try Options(Array(CommandLine.arguments.dropFirst()))
    let geometry = try JSONDecoder().decode(GridGeometry.self, from: Data(contentsOf: options.geometry))
    let samples = try samplePoints(geometry, options)
    // 只请求 PNG 类型，不查询其他类型或修改剪贴板。
    guard let data = NSPasteboard.general.data(forType: .png) else {
        throw Failure("clipboard has no readable PNG")
    }
    let pixels = try raster(data, options.selection)
    var results: [[String: Any]] = []
    var passed = true
    for sample in samples {
        let offset = (sample.y * options.selection.width + sample.x) * 4
        let expected = [Int((sample.rgb >> 16) & 255), Int((sample.rgb >> 8) & 255), Int(sample.rgb & 255)]
        let errors = (0..<3).map { abs(Int(pixels[offset + $0]) - expected[$0]) }
        let alphaError = 255 - Int(pixels[offset + 3])
        let error = errors.max() ?? 255
        let match = error <= options.tolerance && alphaError == 0
        passed = passed && match
        results.append(["row": sample.row, "column": sample.column, "x": sample.x, "y": sample.y,
                        "max_channel_error": error, "alpha_error": alphaError, "passed": match])
    }
    let report: [String: Any] = ["passed": passed, "width": options.selection.width,
        "height": options.selection.height, "tolerance": options.tolerance, "samples": results]
    let encoded = try JSONSerialization.data(withJSONObject: report, options: [.sortedKeys])
    print(String(decoding: encoded, as: UTF8.self))
    return passed
}

do {
    exit(try run() ? 0 : 1)
} catch let error as Failure {
    FileHandle.standardError.write(Data((error.message + "\n").utf8))
    exit(1)
} catch {
    FileHandle.standardError.write(Data("could not read geometry or verify PNG\n".utf8))
    exit(1)
}
