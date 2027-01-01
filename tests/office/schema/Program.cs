using DocumentFormat.OpenXml;
using DocumentFormat.OpenXml.Packaging;
using DocumentFormat.OpenXml.Validation;
using System.Security.Cryptography;
using System.Text.Json;

static OpenXmlPackage Open(string path) => Path.GetExtension(path) switch
{
    ".docx" => WordprocessingDocument.Open(path, false),
    ".xlsx" => SpreadsheetDocument.Open(path, false),
    ".pptx" => PresentationDocument.Open(path, false),
    _ => throw new ArgumentException(path)
};

var validators = new[] {
    FileFormatVersions.Office2016, FileFormatVersions.Office2019,
    FileFormatVersions.Office2021, FileFormatVersions.Microsoft365
}.Select(version => new OpenXmlValidator(version) { MaxNumberOfErrors = 100 }).ToArray();

Console.InputEncoding = System.Text.Encoding.UTF8;
while (Console.ReadLine() is string path)
{
    using var package = Open(path);
    var checks = validators.ToDictionary(
        validator => validator.FileFormat.ToString(),
        validator => validator.Validate(package).Select(error => new {
            id = error.Id, type = error.ErrorType.ToString(), description = error.Description,
            part = error.Part?.Uri.ToString(), location = error.Path?.XPath
        }).ToArray());
    Console.WriteLine(JsonSerializer.Serialize(new {
        sdk = typeof(WordprocessingDocument).Assembly.GetName().Version?.ToString(),
        name = Path.GetFileName(path),
        sha256 = Convert.ToHexString(SHA256.HashData(File.ReadAllBytes(path))).ToLowerInvariant(),
        strict = package.StrictRelationshipFound, checks
    }));
}
