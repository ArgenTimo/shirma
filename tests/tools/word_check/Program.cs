using DocumentFormat.OpenXml; using DocumentFormat.OpenXml.Packaging; using DocumentFormat.OpenXml.Validation;
// Prints per file: number of errors, then each different kind with its count. No document text except attribute values.
foreach (var f in args) {
  try {
    using var d = WordprocessingDocument.Open(f, false);
    foreach (var v in new[]{FileFormatVersions.Office2019, FileFormatVersions.Microsoft365}) {
      var e = new OpenXmlValidator(v){MaxNumberOfErrors=20000}.Validate(d).ToList();
      Console.WriteLine($"{f}\t{v}\t{e.Count}");
      foreach (var g in e.GroupBy(x => $"{x.Id}|{x.Part?.Uri}|{x.Node?.Parent?.LocalName}/{x.Node?.LocalName}|{(x.Description.Length>330?x.Description[..330]:x.Description)}").OrderByDescending(g=>g.Count()).Take(12))
        Console.WriteLine($"   {g.Count()}x {g.Key}  @ {g.First().Path?.XPath}");
    }
  } catch (Exception x) { Console.WriteLine($"{f}\tOPEN FAILED\t{x.GetType().Name}: {x.Message}"); }
}
