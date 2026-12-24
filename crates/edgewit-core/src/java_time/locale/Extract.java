import java.io.*;
import java.nio.charset.StandardCharsets;
import java.nio.file.*;
import java.time.*;
import java.time.format.DateTimeFormatter;
import java.time.temporal.WeekFields;
import java.util.*;
import java.util.function.Function;
import java.util.stream.*;
import java.util.zip.DeflaterOutputStream;

/**
 * Writes `names.bin`, which `locale.rs` reads: the names of months, weekdays and day halves in every locale of
 * Java 25, the version in OpenSearch's image. They are those of Unicode's CLDR 47. Run it with that Java:
 *
 *     javac -d /tmp/extract Extract.java
 *     java -Djava.locale.providers=CLDR -cp /tmp/extract Extract names.bin
 *
 * The file is zlib around lines: the two-letter languages, the countries with the first day of their week (1 is
 * Monday) and the least days in the year's first week, one line for each set of names, an empty line, and then
 * `<language>[_<country>] <line of its names>`. A country is listed only where its names are not its language's. No
 * variant that a mapping can name has names of its own.
 */
public class Extract {
    static String names(Locale locale) {
        Function<String, DateTimeFormatter> in = pattern -> DateTimeFormatter.ofPattern(pattern, locale);
        List<String> names = new ArrayList<>();
        for (String width : List.of("MMM", "MMMM")) {
            IntStream.rangeClosed(1, 12).forEach(at -> names.add(in.apply(width).format(LocalDate.of(2024, at, 1))));
        }
        // January 1st 2024 was a Monday.
        for (String width : List.of("EEE", "EEEE")) {
            IntStream.rangeClosed(1, 7).forEach(at -> names.add(in.apply(width).format(LocalDate.of(2024, 1, at))));
        }
        IntStream.of(0, 12).forEach(hour -> names.add(in.apply("a").format(LocalTime.of(hour, 0))));
        return String.join("\t", names);
    }

    public static void main(String[] args) throws IOException {
        Map<String, Integer> sets = new LinkedHashMap<>();
        List<String> locales = new ArrayList<>();
        Function<String, Integer> number = names -> sets.computeIfAbsent(names, any -> sets.size());
        String[] countries = Locale.getISOCountries();
        Stream.of(Locale.getAvailableLocales()).map(Locale::toString).filter(name -> name.matches("[a-z]+"))
            .sorted().forEach(language -> {
            int own = number.apply(names(Locale.of(language)));
            locales.add(language + " " + own);
            for (String country : countries) {
                int there = number.apply(names(Locale.of(language, country)));
                if (there != own) {
                    locales.add(language + "_" + country + " " + there);
                }
            }
        });
        String weeks = Stream.of(countries).sorted().map(country -> {
            WeekFields week = WeekFields.of(Locale.of("en", country));
            return country + week.getFirstDayOfWeek().getValue() + week.getMinimalDaysInFirstWeek();
        }).collect(Collectors.joining(" "));
        String text = String.join(" ", Locale.getISOLanguages()) + "\n" + weeks + "\n"
            + String.join("\n", sets.keySet()) + "\n\n" + String.join("\n", locales) + "\n";
        try (OutputStream out = new DeflaterOutputStream(Files.newOutputStream(Path.of(args[0])),
                new java.util.zip.Deflater(9))) {
            out.write(text.getBytes(StandardCharsets.UTF_8));
        }
    }
}
